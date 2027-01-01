# Agent Note: Linux Rust 远端助手历史分页隔离烟测

Status: implemented

## Problem

`bridge-remote` 的版本 1 stdio 协议已有合成夹具覆盖 `HistoryPage`、`HistoryDetail` 与跨独立进程复用游标密钥，但此前测试机烟测没有运行这一最新历史分页链路。需要确认 Linux x64 release 二进制在真实 Linux 主机可运行，同时不读取该机用户的 Codex 配置或会话。

## Decision

在 Debian WSL 文件系统构建 `bridge-remote` release 二进制，先核对 SHA-256，再临时上传至用户授权的 `10.17.24.100` 下随机私有 `/tmp` 目录。烟测只创建合成 `$HOME`、`CODEX_HOME`、SQLite 索引、rollout JSONL 与 helper 缓存；所有 helper 子进程均使用绝对路径启动，环境中的 `PATH` 为空。使用独立进程分别请求 `Hello`、`List`、最新 `HistoryPage`、携前页游标的旧页与 `HistoryDetail`，由此验证摘要版本缓存密钥跨 helper 进程有效。

密钥只允许出现在合成 HOME 下 `.cache/codex-mobile-bridge/<helper-digest>/history/cursor.key`，核对历史目录为 0700、密钥为 0600，并确认 Codex home 下没有 `.cache`。测试结束只删除本次创建的 helper、fixture 文件与空目录。

该烟测不调用桌面端 `Remote::ssh`、不接入 Gateway host 路由，不安装持久 helper、不做发布来源验证，也不读写真实 Codex home、会话、密钥或进程。

## Existing decisions reviewed

- [Codex rollout 历史分页与正文读取](../architecture/2026-12-17-rust-codex-rollout-history-pages.md)：定义分页游标、文件版本核验及远端 helper 缓存密钥；本烟测只提供目标 Linux 主机上的执行证据。
- [Linux Rust 远端助手 Hello 烟测](2026-12-17-linux-remote-helper-hello-smoke.md)：记录前一次仅验证 Hello 的真实主机操作，不以本篇结果改写其历史。
- [Rust + Tauri 整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：仍要求显式部署/升级确认、来源与摘要验证，以及 SSH/WSL 主机调用链验收。

## Alternatives considered

只依赖本机合成测试不能证明 release binary 在目标 Linux x64 主机实际启动；使用真实 HOME 或常驻安装会超出验证目标并触碰用户资料。因此采用一次性传输经摘要核验的二进制、合成目录与独立 helper 进程，并在完成后清理。

## Testing

2026-12-17 在 Debian WSL x64 使用 `bash scripts/cargo-linux.sh build --locked --release -p bridge-remote` 构建。SHA-256 `eba28d27e26a79afe2d70c25f5f040b9199d0a3261e72b2ad868ef74d874eb36` 在测试主机复核一致。`10.17.24.100` 返回 Linux x86_64、helper 版本 `0.1.0`；空 `PATH` 的独立 helper 进程成功读取合成列表、返回最新消息 `World`、用下一进程的旧游标读取 `Prompt 2`，并读取 `World` 正文详情。响应 frame 版本和 request ID 均校验通过；游标目录/文件权限分别为 0700/0600，Codex home 没有 cache 写入。本次随机 `/tmp/cmb-rust-history-smoke.*` helper 与合成数据已清理。

## Consequences

增加了当前 Linux x64 helper release 的目标机协议证据，覆盖分页游标跨 helper 重启与正文读取；不证明真实远端会话行为、SSH `Remote::ssh` 调用、部署/升级、安全来源验证或 WSL launcher 已实现。生产 Gateway 尚无远端主机注册及读路由，SSH/WSL session 流程仍未接线，不能将本烟测描述为 Python 远端运行链已退役。
