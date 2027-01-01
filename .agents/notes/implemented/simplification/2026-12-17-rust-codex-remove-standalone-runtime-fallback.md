# Agent Note: Codex 直连移除 standalone 旧运行时回退

Status: implemented

## Problem

Codex 直连运行时发现原本会依据旧 `app-server.pid` 等标记回退到 `packages/standalone/current`。Rust 已停止该回退，但旧 Python 本机与 SSH 连接代码仍会选中 standalone 包，让同一产品的两个实现接受不同的 Codex runtime 布局。

## Decision

Rust 与迁移期 Python 连接器的 managed-runtime 发现只接受 `packages/app-server-daemon/current`。旧 standalone 状态标记不再选择 `packages/standalone/current`；若受管包缺失，各平台仍可从当前 `PATH`、用户本地可执行文件和已安装 Codex App 发现运行时。这些发现途径不是 standalone 包或旧 daemon 协议兼容。

Rust 连接仍只通过已有 `app-server-control.sock` 启动 `codex app-server proxy --sock`，显式绑定选定的 `CODEX_HOME` 并核对 app-server 返回的数据目录。本次也从 Python 本机、SSH 的 managed-runtime 选择里删除 standalone 分支，但不删除尚未迁移的 Python Codex 功能或其独立生命周期；旧 Python 产品链仍按整体迁移验收逐步退役。

## Existing decisions reviewed

- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：保留已存在 socket、受管 runtime 和不启动 daemon 的连接边界；本篇只移除 standalone 可执行文件回退。
- [Codex 直连只保留新版 app-server 连接](2026-12-17-codex-direct-connection-retire-legacy-fallback.md)：后续进一步移除旧 `app-server.pid` owner 记录和 Python 连接失败自动启动；本篇仍只描述可执行文件布局。
- [Rust Codex 指定 home 代理](../architecture/2026-12-17-rust-codex-selected-home-proxy.md)：继续绑定目标 `CODEX_HOME` 并核验 initialize 返回值，不改变代理协议。
- [Windows Rust 预览 SSH 只读路由](../architecture/2026-12-17-rust-ssh-readonly-gateway.md)：远端 helper 的版本摘要和 HostId 路由独立于本机 Codex runtime 选择，不扩展远程写入。

## Alternatives considered

保留 standalone 检测能让只安装旧 standalone 布局的用户继续被识别，但会延续用户已要求移除的旧连接兼容，并以历史状态标记推断当前运行时所有权，因此不采用。删除所有 `PATH`、用户本地和 Codex App 发现途径也可进一步收窄来源，但它们是当前 Linux/macOS CLI 与多平台 App 的有效 runtime 来源，不是 standalone 旧布局兼容，因此保留。

## Testing

Rust runtime 单测验证专用 daemon 包优先、旧 standalone 标记及可执行文件不再被选中、专用 `current` 断链时不回退到 standalone，以及无受管运行时时保持缺失。Python 回归测试验证本机 managed 选择和 SSH helper 不再选择旧包，同时保留当前路径运行时发现。远端模型目录纵向切片另验证版本 2 stdio 协议、拒绝版本 1 helper、CC Switch/Magpie catalog 只读路由、保存 HostId 到 alias 映射、非法 scope、未知主机及错误不回退本机。

## Consequences

Rust 与 Python 直连都不再隐式支持 `packages/standalone/current`，也不因旧状态文件恢复旧包选择。只有旧 standalone 安装且没有其他当前可发现 runtime 的环境会明确报告找不到受支持运行时；用户需使用受管 daemon 或当前支持的 Codex CLI/App 安装。尚未迁移的 Python Codex 能力仍存在，但它不再兼容这一旧 runtime 布局。
