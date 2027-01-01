# Agent Note: Rust Codex 会话永久删除运行链

Status: implemented

## Problem

原版会话菜单对本机 Codex 提供删除预览和二次确认。Rust Gateway 没有删除路由，网页会把删除请求落入未实现分支。永久删除是不可逆的原生 thread 写入，必须绑定用户确认的 scope、当前 owner 和一次性回执，不能因为网络超时自动再次删除。

## Decision

Rust Gateway 现在提供 GET/POST `/api/sessions/{id}/delete`。预览只接受本机 host、已显式恢复且 owner 仍有效的会话，返回一个只包含当前 thread 的 scope、标题和 `subagentCount=0`。当前 Rust 索引没有可核验的 parent/child 关系，因此不会合成或扩大删除子树。写入体要求非空 request UUID、`confirmed=true`、scope 精确等于当前 thread，并对 retry 标识做有界校验。

`bridge_app::submit` 记录 `Operation::Delete { scope }`。`LiveCodexThread` 在调用 `thread/delete` 前核验 owner、proxy generation、运行时身份、idle 状态、待确认请求、活动标志、后台终端和活动目标，活动任务不会被自动停止。native response 返回成功才标记 `confirmed`；未知结果返回 `delete_result_unknown`，不会自动重试。Journal 以完整 owner 和 operation kind 保存 unknown deletion UUID。预览返回当前 owner 下所有待核对 UUID，写入必须回传精确集合；Gateway 按 thread 串行化删除写入，只有新删除得到 accepted 后，Journal 才在一个事务内再次核对该集合并解决旧回执。确认删除后 Gateway 和 Tauri 都关闭并移除当前 live session，刷新原版列表。

原版 web 菜单在 Rust Codex 详情没有 `connected=true` 时隐藏删除入口，避免未恢复会话显示必然失败的写入。Tauri 命令宿主增加 `codexSessionDelete`，复用相同 Operation 和 Journal，不新增页面。

## Alternatives considered

直接删除 rollout 文件或 SQLite 行可以绕过原生执行者，但会留下索引、事件和 live owner 不一致，因此不采用。根据文件名或历史字段猜测子任务范围会误删不属于当前 thread 的内容，当前 Rust 没有可靠 parent/child 凭据，因而只支持精确单 thread scope。超时后复用同一请求 UUID 可以减少用户操作，却无法证明第一次删除没有生效，可能重复发送不可逆操作，因此只保留 unknown 并要求用户在原客户端核对。

## Consequences

已核验、空闲的 live Codex 会话现在可以从原版菜单完成单 thread 永久删除，确认流程、scope 展示和列表刷新保持一致。删除回执与完整 owner 绑定，重复 UUID 不会再次派发原生请求。

当前实现不会替用户停止任务，也不会自动恢复离线会话或推断子任务。活动任务、审批请求、后台终端、活动目标、身份变化、scope 不匹配、变化或重复的 retry 集合和不确定结果都会 fail closed。真实 Windows Codex owner 和真实 Linux `bridge-cli` 用户会话尚未现场执行，Windows 包只完成打包与隔离安装事务验证。

## Verification

- `cargo test --locked --offline --workspace` 通过，1112 项通过、6 项忽略。
- `cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、Windows MSVC all-targets check 和 `node scripts/check-rust-boundaries.cjs` 通过。
- `node --test tests/rust-gateway-codex-delete.test.cjs`、Journal retry 集合测试、5 个 Rust Codex 路由回归和原版 204 个前端测试通过，`npm run verify-notes` 通过 662 篇笔记及 5 个归档封印。
- Windows x64 预览包、隔离安装事务、崩溃恢复、幂等和回滚通过；Debian WSL 的 Linux CLI 包 checksum 与 payload 检查通过。
