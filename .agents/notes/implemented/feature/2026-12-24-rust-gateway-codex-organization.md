# Agent Note: Rust Codex 原生会话分类运行链

Status: implemented

## Problem

原版会话菜单的项目和分区面板会读取原生侧边栏，再把选择写回当前 Codex thread。Rust Gateway 没有分类读写路由，原版界面在 Rust 会话上无法完成项目或分区调整。分类请求同时依赖 thread 身份、当前项目/分区和分页列表，不能接受网页传来的路径或任意 app-server RPC。

## Decision

Rust Gateway 现在提供已认证的 GET/POST `/api/sessions/{id}/organization`。读取和写入都只接受 `host=local` 与已经显式恢复的 live owner。Rust 通过原生 `thread/read`、分页 `project/list` 和 `threadSection/list` 生成原版菜单所需的 `projectId`、`sectionId`、项目列表、分区列表和不含秘密的 thread identity。分页游标绑定当前请求，最多读取 100 页，每项只接受有界的 id/name。

写入体包含非空 request UUID、`kind`、`targetId` 和 `expectedId`，拒绝未知字段、控制字符、超长标识、已移除目标和过期的当前分类。`bridge_app::submit` 记录 `Operation::Organization`，`LiveCodexThread` 在写入前两次读取并核对 thread id、cwd、provider、当前分类和 owner/generation，再调用 `thread/metadata/update` 或 `thread/section/move`。写入后重新读取并确认分类与 identity，无法确认时返回 `organization_result_unknown`，不会自动重试。

Tauri 命令宿主增加 `codexSessionOrganization`，复用同一 native Operation、owner 检查和 Journal。原版 web 菜单继续使用现有 `session-menu.js`，没有新增页面或迁移控件。

Windows 原版会话菜单的 `codexSessionOrganization` 复用上述读写。通过 [Hosted 私有连接](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md#原版侧边栏和归档)读取当前 App 的目录时，同一目录跨页重复的标识会让目标选择产生歧义，因此拒绝本次列表。派发前重新检查目标仍在新列表内。项目更新要求返回相同线程和目标项目，分区移动要求空对象回执，然后复核 owner 和原生分类。

## Alternatives considered

直接维护 Bridge 自己的项目/分区表可以离线工作，但会让原生 Codex 侧边栏和 Bridge 列表分叉，因此不采用。把分类请求转成任意 app-server 方法代理会扩大网页能力面并绕过字段白名单，因此不采用。只写入而不回读可以减少调用，却无法发现其他客户端并发修改或原生身份变化，因而保留写前双读和写后确认。

## Consequences

Linux Rust Gateway 与 Windows Tauri 控制面现在可以在已核验 live session 上读取和修改原生项目/分区，原版菜单的选择、刷新和确认语义保持一致。请求标识、owner、cwd、provider 和分类期望值都由 Rust 绑定，重复 UUID 不会再次派发原生写入。

未恢复会话不会被分类入口隐式唤醒。原生列表过长、游标重复、身份变化、目标被删除、待确认状态或写入结果不明都会 fail closed，用户需要刷新或在原生客户端核对。真实 Windows Codex owner 和真实 Linux `bridge-cli` 用户会话尚未现场执行，Windows 包只完成打包与隔离安装事务验证。

## Verification

- `cargo test --locked --offline --workspace` 通过，1112 项通过、6 项忽略。
- `cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、Windows MSVC all-targets check 和 `node scripts/check-rust-boundaries.cjs` 通过。
- `node --test tests/rust-gateway-codex-organization.test.cjs`、5 个 Rust Codex 路由回归和原版 204 个前端测试通过，`npm run verify-notes` 通过 662 篇笔记及 5 个归档封印。
- Windows x64 预览包、隔离安装事务、崩溃恢复、幂等和回滚通过；Debian WSL 的 Linux CLI 包 checksum 与 payload 检查通过。
