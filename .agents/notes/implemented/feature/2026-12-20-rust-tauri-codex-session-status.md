# Agent Note: Tauri 本机 Codex 单会话运行状态

Status: implemented

## Problem

会话索引和保存历史已经可以在无 Gateway 的 Tauri 桌面中读取，但页面无法区分某条本机会话是否仍由已运行的 Codex app-server 加载。若直接恢复、发送或扫描全部会话，会把只读观察扩大为运行时控制，并可能唤醒 daemon。

## Decision

Tauri 增加 `codexSessionStatus` 本机只读命令，只接受 `{thread}` UUID。命令从已选 Profile 的 `CODEX_HOME` 调用 `bridge-codex` 的 `Codex::observe`；该观察先检查现有 `app-server-control.sock`，再以有界的 `thread/loaded/list` 和目标 `thread/read(includeTurns:false)` 读取元数据。它不启动 daemon、不恢复线程、不读取消息正文、不发送写 RPC，也不使用 Bridge Gateway 或本机管理 IPC。

返回值固定投影为请求 `thread`、`loaded`、`reason`、`status`、`source`、`provider`、`cwd` 和 `ownerVerified`，不暴露短命 `proxyGeneration`。缺少 socket 返回 `loaded:false, reason:runtimeNotRunning`；线程未加载返回 `notLoaded`；连接、索引或协议错误显式失败，不伪装成未加载。桌面为状态读取设置 4 槽有界队列，避免用户连续点击制造无界并发。`ownerVerified` 只是观察元数据，不能启用恢复、发送或停止权限。

概览列表为每一行提供独立的“检查状态”按钮，与历史按钮分离。默认不探测；展开后显示加载、未加载、运行时未启动或安全错误，使用 `textContent` 渲染，并可显式重试。每个状态请求绑定 thread 与 generation，收起行或切换搜索后丢弃迟到响应。

本决定复用[被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)的 owner、socket 和 `includeTurns:false` 约束，并继续遵守[Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)的无 Gateway 边界。

## Alternatives considered

通过桌面 Gateway HTTP `/observe` 可以复用旧页面接口，但会重新引入已退役的桌面 Gateway 生命周期，不采用。自动 resume 后再读取状态可以覆盖未加载线程，却会改变只读操作并唤醒原生运行时，不采用。扫描所有索引会造成启动时探测风暴，也不能证明线程已加载，不采用。把 `bridge-app::SessionObserver` 直接加入桌面依赖可以调用 trait，但会扩大桌面依赖方向；改为 `bridge-codex` 的公共 inherent `Codex::observe` 保持桌面只依赖 Codex 适配器。

## Consequences

Windows Rust 桌面可以在不启动 Codex 或 Bridge 服务的情况下按需显示单个会话的当前加载状态，运行时缺失和未加载语义保持可区分。状态检查不会授予写权限，也不会替代后续显式恢复/发送/停止切片。状态读取队列满时请求失败关闭，用户可显式重试。真实 Windows owner/socket 仍需单独验收；合成和缺 socket 回归不代表真实 Codex 运行状态。

## Testing

Rust Desktop 测试覆盖严格字段和 UUID 校验、缺 socket 的 `runtimeNotRunning` 投影、4 槽队列满拒绝及隐藏 `proxyGeneration` 的只读投影。现有 `bridge-codex` fake app-server 观察测试继续覆盖 loaded/list、精确 thread/read、卸载竞态和 `includeTurns:false`。Node UI 测试覆盖默认不调用、逐行 UUID 路由、运行时未启动/未加载/已加载文案、纯文本渲染、重试和收起后的迟到响应丢弃。WSL Linux ext4 全工作区回归为 360 项通过、1 项忽略；真实 Codex socket 当前不可用时不启动、恢复、停止或读取用户会话。
