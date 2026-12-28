# Agent Note: Rust 历史空窗口与超长记录续页

Status: implemented

## Problem

有界 rollout 窗口可能只包含过程、填充或无法投影的记录。后端为这类窗口返回空 `rows`、`hasMore=true` 和向旧处前进的 `before`；Web 却把所有带 `hasMore` 的空页视为 stalled，且不提交任何新游标，导致用户重复请求同一页。若 8 MiB 对齐点落在超长末尾记录中，向前找换行会直接到文件尾，无法继续到较旧对话。

## Decision

Rust Codex 历史分页在空窗口上保留有界、不透明游标。Web 只在游标缺失、不变或回环时认定 stalled；每次手势最多读取四页，将最后游标提交给下一次手势。对与窗口边界相交且超过 8 MiB 的末尾记录，后端最多反向读取 16 MiB 找到其起点，返回空页并推进到更旧位置；超出上限或不存在更旧历史时明确失败，不执行无界扫描。

该边界是 Codex rollout 历史分页契约的一部分，详见[Rust Codex rollout 历史续页](../architecture/2026-12-17-rust-codex-rollout-history-pages.md)。

## Alternatives considered

把任何空页判定为 stalled 可以简单防止循环，但会永久阻断没有普通对话消息的有效窗口，因此不采用。无上限反向扫描能继续跳过任意大的 JSONL 行，却会让损坏或异常记录导致不可控 I/O，因此采用明确的 16 MiB 对齐预算。

## Testing

2026-12-17 验证：`cargo test -p bridge-codex history::tests:: --locked` 9 项通过；Windows 与 Debian WSL 的 `cargo test --workspace --locked` 均通过（119 项通过、1 项忽略），两端 Clippy、Rust 格式和架构边界检查通过。`tests/timeline-pagination.test.cjs` 20 项通过，`npm run verify-notes` 468 篇笔记通过。`npm run test:desktop` 为 2,428 项通过、1 项失败、9 项跳过；唯一失败是 Harmony 资源夹具无法在当前 Windows PATH 解析 `python3`，与分页改动无关。Windows x64 包构建及隔离安装/备份/回滚通过。所有分页夹具只访问临时 JSONL，不读取真实 Codex 历史。

## Consequences

有界纯过程窗口不再阻塞历史向旧处翻页，单个超长末尾记录不会生成无效游标或让客户端反复请求同一位置。超过单行显示上限的记录可能被跳过，但仍可继续访问其前面的较旧历史；超过反向对齐预算或没有更旧历史时请求显式失败。每次用户手势最多自动读四页，保持网络/磁盘工作可控。
