# Agent Note: Rust 只读读取旧版 API 保存凭据

Status: implemented

## Problem

Rust `bridge-storage` 已有按精确 ID 读取旧 ChatGPT `auth.json` 的安全边界，但 Python 保存的 API 档案仍把密钥放在账号子目录的 `api.json`。直接连接 Tauri 或把该密钥写入新 Rust 资料目录，会把秘密暴露给 UI，或在 Windows 静态保护尚未验收时形成未经验证的新凭据存储。账号读取不能据此取得活动配置所有权，也不能启用切换。

## Decision

`bridge-storage::read_legacy_api_account(accounts_dir, id)` 只接受 32 位小写十六进制 ID，要求旧索引中恰好一条 `kind=api` 记录，并有界读取 `name`、`baseUrl` 与可选 `model`。API 地址必须是 HTTPS；HTTP 仅接受 `localhost`、`127.0.0.1` 或回环 IPv6，不接受用户信息、查询、片段或空白。函数随后只读取目标档案目录的 `api.json`，要求 `key` 为 1–8192 字符且不含控制字符。

读取全程沿用旧档案读取器的非链接普通文件、reparse point、文件大小、目录与文件身份核验。返回类型不实现 `Debug`、`Clone` 或 Serde；API key 只通过显式访问器提供，并由 `Zeroizing<String>` 清理。Tauri 账号页现在使用读取器只判断旧保存档案的本地结构，并只回传 `verified`/`unavailable` 状态；API key 不进入 DTO、UI、日志或网络请求。读取器不写回旧 Python 资料或当前 Codex 配置，也不作为账号切换输入，消费边界见[只读核验旧保存凭据结构](2026-12-21-rust-tauri-saved-credential-status.md)。

该读取只证明档案格式和本地路径边界，不验证 API key 是否有效，也不把 URL 当作远端授权证明。跨平台私有保存账号库需先另行落实 Windows ACL、reparse/硬链接及 Linux/macOS 权限与原子写入验证。

本篇扩展[Rust 只读读取旧版 ChatGPT 保存凭据](2026-12-20-rust-storage-saved-chatgpt-credential-reader.md)的 Rust-only 精确档案读取边界，并由[只读核验旧保存凭据结构](2026-12-21-rust-tauri-saved-credential-status.md)作为唯一当前 UI 消费者；它不改变[持久账号切换回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)中的只读与 fail-closed 约束。

## Alternatives considered

把 API key 直接放入 Tauri response 可更快复用现有账号 UI，但会跨过本机命令边界并暴露凭据，拒绝。立即建立跨平台加密 vault 可以完整支持档案 CRUD，但 Windows ACL 与其他平台持久秘密保护尚未形成可验收契约；本篇只提供受限读取，不持久化秘密。读取索引中的 `activeId` 并据此启用切换也不能证明当前 Codex owner 或防止 CC Switch、Magpie 及未知工具并发改写配置，拒绝。

## Consequences

Rust 现在能在受限 storage 层读取旧 API 档案中的一个精确密钥，并在 Tauri 中只投影结构核验状态；旧索引、凭据和活动 `.codex` 配置保持不变。代价是这仍不是保存账号 CRUD、网络模型查询、凭据迁移或切换功能。只要活动 owner、外部写入竞争和静态凭据保护没有独立验证，账号切换必须保持关闭。

## Verification

- 合成 `tempdir` 测试覆盖精确 API 档案读取、本机 HTTP 允许规则、非 API/重复 ID、缺失字段、无效 URL、空/超长/含控制字符密钥，以及 Unix 符号链接拒绝；测试不访问真实账号目录。
- Windows `cargo test --locked -p bridge-storage`：54 项通过；`cargo fmt --all -- --check` 与 `cargo clippy --locked -p bridge-storage -- -D warnings -A dead_code` 通过。
- `node scripts/check-rust-boundaries.cjs` 验证 12 个 workspace crate 通过；`npm run verify-notes` 验证 595 篇笔记。macOS 与 Linux 原生存储语义仍待平台验收。
