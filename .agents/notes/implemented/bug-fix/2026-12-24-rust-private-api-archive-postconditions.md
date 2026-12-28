# Agent Note: 本机私有 API 档案写后复核、已有数据保护与原子替换契约

Status: implemented

## Problem

私有 API 档案原先在原子替换前核验目标，替换后直接返回内存记录；若目标在落盘期间变化或磁盘文件被并发替换，调用方无法据此证明落盘状态。原有回归在删除最后一条记录后才检查 Windows 密文，未能覆盖非空档案的 DPAPI 保护；损坏档案的 JSON 反序列化错误链可能携带未知字段名，名称与模型字段也未在存储层拦截 Unicode 格式控制字符（`Cf`）。此外，`rust/storage/src/profile.rs` 的原子替换 `replace` 尚未迁移 Windows 瞬时共享拒绝有界重试与链接目标拒绝契约，高频落盘在 Windows 上会触发 `os error 5`；`bridge-model-catalog` 也需要自身拒绝远端明文 HTTP 与上游模型字段回显请求凭据。

## Decision

`rust/storage/src/api_archive.rs` 在每次读取与获取写锁前复核资料目录类型：Windows 拒绝链接或重解析目录，Unix 核验当前有效用户与 `0700` 私有权限。已有非私有目录或文件、硬链接、Windows 明文档案均拒绝读取和写入，不自动修复权限、不导入秘密，也不覆盖原始字节。

写入维持目录锁、期望 revision、完整记录验证与原子替换顺序。目标核验回调改为可重复调用的 `FnMut`，在替换前与替换后各执行一次；替换后重新走实际 `ApiArchive::read` 路径，核验 DPAPI 或 Unix 文件权限、结构、scope 与预期落盘 revision 后才返回读取结果。写后核验失败只返回错误：此时落盘结果属于未知状态，存储层不回滚、不重试、不自动重放。API key 限制为 1 至 8192 字节可打印非空格 ASCII（`0x21..=0x7e`），名称与模型同步拒绝控制字符和 Unicode 格式控制字符（`Cf`）；JSON 解码失败丢弃底层解析器文本，完整错误链只保留固定提示；对外 `SavedApiRow` 仅序列化 `id`、`name`、`baseUrl`、`model`。

`rust/storage/src/profile.rs` 的 `replace` 对齐原 Python 本机私有写入契约：写入前拒绝符号链接或重解析父目录与目标文件，临时文件完成 `sync_all()` 并释放写句柄后再执行持久化；Windows 仅对瞬时共享或锁冲突（`ERROR_ACCESS_DENIED=5`、`ERROR_SHARING_VIOLATION=32`、`ERROR_LOCK_VIOLATION=33`）在 2 秒窗口内按 50 毫秒间隔重试，超时或其他错误立即失败、保留目标原文件并清理临时文件。

`rust/model-catalog/src/lib.rs` 在发起连接前统一校验 URL 仅允许 `https://` 或本机 loopback（`localhost`、`127.0.0.1`、`::1`）上的 `http://`，并在解析出模型列表后拒绝任何在模型 `id` 或 `name` 中回显请求凭据（Bearer token 或敏感认证头）的响应，统一返回固定脱敏错误。

## Existing decisions reviewed

- [原版 Codex 账号页独立管理本机 API 档案](../feature/2026-12-24-rust-tauri-codex-api-archive.md)：部分重叠，本篇补齐存储层写后复读证据、已有数据保护和共享模型目录纵深脱敏，不修改他组笔记及 `desktop`。
- [旧 API 凭据只读](../feature/2026-12-21-rust-storage-saved-api-credential-reader.md)、[只读账户档案](../feature/2026-12-20-rust-tauri-readonly-account-archive.md)：继续约束旧 Python 账户资料只读，不因新私有档案可写而启用旧凭据迁出或账号切换。
- [持久账号切换回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)：部分重叠，沿用写入结果未知时不回滚、不自动重放原则；本篇不启用账号切换。
- [活动 API-key 模型目录](../feature/2026-12-19-rust-openai-api-model-catalog.md)：部分重叠，保留 12 秒超时、1 MiB 上限与拒绝重定向，在共享客户端补齐远端明文 HTTP 拒绝与凭据回显拦截。
- 已检索 `proposed`、`implemented`、`rejected` 中私有 API 档案与原子替换相关笔记，无须归档或删除的旧提案。

## Alternatives considered

替换后直接返回序列化前的内存结构可以省去一次磁盘读取与二次目标核验，但无法证明写后磁盘文件与目标作用域仍一致，拒绝。写后校验失败时自动写回旧字节看似能恢复调用前状态，却可能覆盖并发写入并把未知结果伪装成未发生，违背未知写入不重放契约，拒绝。对已有 Windows 明文档案自动补 DPAPI 加密或对非私有 Unix 目录自动 `chmod` 可减少手工处置，但会构成未经授权的秘密迁移或掩盖权限异常，拒绝并保持 fail-closed。对所有 Windows `replace` 错误无差别重试会拖慢真实权限配置错误，因此仅限 `5`、`32`、`33` 三个共享冲突码且限制 2 秒上限。

## Consequences

私有 API 档案的每次成功更新现在具备写前与写后双重目标核验及落盘复读证明；Windows 非空档案 DPAPI 密文、明文拒绝、硬链接拒绝、错误链脱敏、Windows 瞬时共享拒绝重试与共享模型目录凭据回显拦截均有独立 Rust 回归测试覆盖。代价是每次档案更新增加一次磁盘读取与 DPAPI 解密（或 Unix 元数据校验），且调用方传入的目标核验闭包必须是无副作用的可重入检查；写后异常仍须由上层提示刷新而不能自动重试。

`bridge/features/accounts/*.py` 与 `tests/test_accounts*.py` 仍覆盖完整账号切换、登录进程生命周期、WSL 账户同步与 Gateway HTTP 账户路由，当前 Rust 仅实现只读快照、切换预检回执与私有 API 档案，尚未形成完整等价替代；按“只删有 Rust 等价且验证过的 Python”规则，本轮保留这些 Python 文件不删除。

## Verification

- 使用 `.tmp/` 下指向本工作树真实源码的离线隔离 workspace（不改根 `Cargo.lock`）在 Windows 实测通过：`cargo test --offline --locked -p bridge-storage -p bridge-model-catalog -- --test-threads=1`（`bridge-storage` 104 项通过、`bridge-model-catalog` 4 项通过）与 `cargo clippy --offline --locked -p bridge-storage -p bridge-model-catalog --all-targets -- -D warnings` 零警告通过。
- `rustfmt --edition 2024 --check` 检查本次修改的全部 Rust 文件通过；归档封印与本篇笔记目录位置、相对链接及格式校验通过。
- 根工作区 `Cargo.lock` 统一同步后，`cargo test --offline --locked -p bridge-storage -p bridge-model-catalog -- --test-threads=1`、`cargo clippy --offline --locked --workspace --all-targets -- -D warnings`、`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 均通过。Unix `0600`/`0700` 非私有拒绝分支已随条件编译测试落盘，待 Linux 环境复跑确认。所有测试均使用合成凭据与临时目录，未读取真实凭据或连接真实服务。
