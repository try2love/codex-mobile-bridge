# Agent Note: Rust 只读读取旧版 ChatGPT 保存凭据

Status: implemented

## Problem

Rust 账号页需要继续保持只读，但后续 Rust 内部迁移步骤需要一个可审计的原始凭据读取边界。直接在 Tauri 命令中解析旧档案会让 UI 层接触 OAuth 内容，也可能把 Python 的账号切换行为过早带入桌面端。

## Decision

`bridge-storage::read_legacy_chatgpt_account(accounts_dir, id)` 只接受格式受限的 32 位小写十六进制档案 ID。它先验证旧 `accounts/index.json` 是非链接普通文件并有界读取，要求目标 ID 唯一、`kind` 为 `chatgpt` 且名称、邮箱、`accountId`、三项 `tokenOwner` 均存在且彼此一致；随后只打开该 ID 子目录中的普通 `auth.json`，比较 `tokens.account_id` 与未验证签名的 ID token `sub`/`email` claims，并与索引 owner 再次核对。读取前后同时复核索引、资料根目录、目标档案目录和凭据文件身份。拒绝符号链接/reparse、非普通文件、身份 ID 不可用、大小或数量超限、损坏 JSON、缺字段、重复目标 ID、非 ChatGPT 档案以及身份变化。

返回的 Rust 类型不实现 `Debug`、`Clone` 或 Serde；原始凭据字节和解析中的凭据 JSON 在释放时清零，使用 workspace `zeroize`。该 API 仍只作为 storage crate 的 Rust 内部原语使用；Tauri 账号列表现在调用它确认旧保存档案的结构与身份绑定，并仅投影 `verified`/`unavailable`，不序列化或发送 `auth_json`。它不改变旧版 index 列表 API，不写入、复制、切换或激活账号，也不进入任何切换路径，详见[只读核验旧保存凭据结构](2026-12-21-rust-tauri-saved-credential-status.md)。

## Existing decisions reviewed

- [Tauri 只读展示旧账号档案元数据](2026-12-20-rust-tauri-readonly-account-archive.md)：索引列表仍只投影白名单元数据；当前页面对每个档案只显示本地凭据结构状态，不显示凭据值。
- [Tauri 本机 Codex 只读账户页](2026-12-20-rust-tauri-readonly-codex-account-page.md)：活动身份仍来自当前 Codex app-server，账号写操作、导入、切换和额度操作仍不可用。
- [Rust Codex 活动身份只读快照](2026-12-19-rust-codex-account-identity-snapshot.md)：不把保存档案或凭据当成当前活动身份，也不向远程网页暴露本机身份。

## Alternatives considered

让只读账号列表顺便读取每个档案的 `auth.json` 会扩大读取范围并增加秘密处理面，拒绝。把读取 API 接到 Tauri 以便未来页面直接切换账号会暴露原始凭据并跳过事务、owner、桌面生命周期和未知结果恢复设计，拒绝。复制凭据到另一份 Rust 配置也会增加双写与迁移风险，拒绝；先提供仅由 Rust 调用方显式指定单个已保存 ID 的有界读取能力。

## Consequences

后续 Rust 迁移现在已有[账号切换持久回执状态机](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)，但它只为已验证的事务记录不可重放阶段，不会调用本 API 或写入 Codex。当前桌面继续只展示已有安全元数据，调用本 API 不会改变用户账号。解析只证明旧索引、存储内容和 JWT claims 的内部一致性；它不验证 JWT 签名、有效期或远端授权，不证明账号可登录，也不提供防御同一用户权限下所有并发恶意写入的事务锁。真实账号数据未用于实现或测试。

## Verification

- `bridge-storage` 合成 `tempdir` 测试覆盖正常读取、非 ChatGPT/非法 ID、缺失或畸形 token owner、重复 ID、JWT 格式与 claims 不匹配、邮箱不一致、大小限制、文件/目录身份变化及 Unix 符号链接拒绝。
- 只读索引 API 未改变；测试仅创建临时合成 `index.json` 与 `auth.json`，不接触真实用户账号目录。
- Windows x64 `cargo test --offline -p bridge-storage`：42 项通过；WSL Linux x86_64 同命令：46 项通过。`cargo fmt --all -- --check` 通过；Rust 依赖边界检查通过 12 个包；`npm run verify-notes` 验证 590 篇笔记。
- Windows 测试编译并运行了 Win32 handle identity 路径，但没有合成 Windows reparse point fixture；macOS 和其他 Linux 发行环境仍未验收。

## Related files

- `rust/storage/src/saved_account.rs`
- `rust/storage/src/lib.rs`
- `rust/storage/Cargo.toml`
