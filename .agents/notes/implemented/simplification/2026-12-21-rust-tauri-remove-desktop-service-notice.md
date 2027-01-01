# Agent Note: 移除桌面 Gateway 提示

Status: implemented

## Problem

Tauri 概览重复展示桌面不运行 Gateway、服务模式使用 Linux `bridge-cli` 以及退出桌面即结束程序的说明。用户要求移除界面中的这块提示，不改变程序生命周期。

## Decision

Tauri 概览不再渲染 Gateway 提示。源码 HTML 与 Rust 内嵌资源移除对应标记，渲染器移除 `cli-only` 模式下显示提示的逻辑，桌面回归断言两份 HTML 均不含提示。这只改变展示：Tauri 仍为随窗口退出的本机命令宿主，Linux `bridge-cli` 仍为 Gateway 服务入口，遵循[桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Alternatives considered

无。

## Consequences

概览不再重复说明服务模式，也不再占用顶部卡片空间。桌面与 CLI 的架构和退出边界不变；功能说明仍保留在平台文档，不另增替代提示。

## Verification

- 初次移除时 `node --test tests/desktop.test.cjs` 为 120 项通过，`npm run test:desktop` 为 2549 项通过、10 项跳过；后续定向执行桌面、活动身份和模型目录测试共 126 项通过。桌面测试核验两份 HTML 均不含提示文字。
- 初次验证的 `cargo test --locked -p bridge-desktop -p bridge-storage` 为 145 项通过，strict Clippy 与 Windows x64 `cargo check` 通过；当前格式检查及 Rust 13 包边界检查通过。测试数量对应各自当时切片，不代表全量迁移验收。
- Windows `0.1.0` 初次移除提示的事务 `.local/windows-preview/20261221-153947-672/record.json` 为 `installed`。后续安装事务 `.local/windows-preview/20261221-184837-422/record.json` 同样为 `installed`，安装 EXE SHA-256 实测与其记录一致：`97e93b25ac59cbd06e395ef4c15012e53686d56864c409be4dd733f1f90dcbc3`。
- 后续复核时安装程序 PID 为 `12912`，窗口标题为 `Codex Mobile Bridge`，句柄非零且响应正常；本次复核不操作真实会话或 provider，也不以进程存在替代 GUI 原生验收。
