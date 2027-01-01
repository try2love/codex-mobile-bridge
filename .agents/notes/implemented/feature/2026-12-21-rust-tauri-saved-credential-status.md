# Agent Note: Tauri 只读核验旧保存凭据结构

Status: implemented

## Problem

Tauri 已能从旧 `accounts/index.json` 显示已保存账号的安全元数据，但即使档案目录内的 `auth.json` 或 `api.json` 缺失、损坏、链接到其他位置或与索引身份不一致，页面仍无法区分。直接把旧凭据返回给 renderer、自动登录或执行账号切换都会扩大秘密与 owner 风险；尤其不能把当前 CC Switch、Magpie 或未知 provider 的配置当作 Bridge 私有账号来改写。

## Decision

`Console::account_list_snapshot` 先用 `read_legacy_account_index` 读取受限元数据，再调用 storage 层 `read_legacy_account_credential_states` 一次打开并校验索引，随后只对已保存的每个固定小写十六进制档案 ID 读取目标凭据文件。调用不接受 renderer 提供的路径、provider 或档案目录。只有 reader 校验了普通文件、稳定文件/目录身份、索引唯一性和档案字段一致性后，Tauri 才在行上返回 `credentialState: "verified"`；reader 出错、字段不一致或凭据缺失时统一返回 `credentialState: "unavailable"`，不把本地错误正文传到 UI。批量 helper 避免按档案数重复解析整个索引。

凭据结构状态仅说明本地档案结构和字段绑定通过检查。返回的状态省略 `auth_json`、API key、token、base URL、token owner、文件路径和 reader 错误。旧档案只读，Windows 默认入口的[停止态选择](2026-12-28-windows-codex-saved-selection.md)另需本机签发的票据。凭据结构核验无法证明 JWT 时效或远端授权。

该读取不发网络请求、不读取在线额度、不访问 Codex 会话、不扫描 CC Switch/Magpie 配置、不更新或修复任何文件，也不修改 Linux CLI 的只读账号 API。Tauri 仍由本机 `desktop_action` 直接执行，不链接 Gateway、不创建 Bridge 管理 IPC；只有 Linux `bridge-cli` 提供 Gateway 服务。

本篇部分补充[Tauri 只读展示旧账号档案元数据](2026-12-20-rust-tauri-readonly-account-archive.md)：列表仍只允许安全字段且不改变当前身份，但每条档案现在额外产生只读凭据结构状态。两个精确档案 reader 的边界见[Rust ChatGPT 保存凭据读取器](2026-12-20-rust-storage-saved-chatgpt-credential-reader.md)和[Rust API 保存凭据读取器](2026-12-21-rust-storage-saved-api-credential-reader.md)。这不接入[持久账号切换回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)的写入状态机。

## Alternatives considered

- **继续只读索引元数据** — 最小化秘密读取，但无法指出旧档案是否仍有可安全核验的凭据文件，拒绝继续将其作为唯一页面状态。
- **把原始凭据交给 Tauri renderer 或复制进 Rust profile** — 可以复用旧 UI，但会越过本机命令的秘密边界、创建第二份写入状态或改变资料所有权，拒绝。
- **恢复完整登录、额度和切换操作** — 能更接近 Python 能力，但当前缺少已核验的 owner、任务静止和外部配置竞争证明，不作为只读切片的一部分。

## Consequences

Windows Tauri 账号页能区分本地保存档案通过结构核验与无法核验，同时不会让 renderer 得到秘密或更改旧资料。状态完全由本地 Rust reader 得出，未知和读取错误总是“无法核验”。代价是此状态不是在线可用性证明；切换、登录、额度查询、真实 CC Switch/Magpie owner 兼容与 macOS 原生验收仍未通过本篇实现或证明。

## Verification

- WSL Debian ext4 `cargo-linux.sh test --locked -p bridge-storage -p bridge-desktop`：Storage 59 项、Desktop 66 项通过；`cargo test --locked --workspace --quiet` 全工作区 489 项通过、2 项忽略。Desktop/Storage Clippy、`cargo fmt --all -- --check` 与 12-package Rust boundary 检查通过。
- `tests/accounts-ui.test.cjs` 与 Windows 打包入口回归共 87 项通过；完整 `npm run test:desktop` 为 2530 项通过、9 项按既有平台条件跳过、无失败。
- Rust Desktop 合成 `tempdir` 用例覆盖 API key 不进入响应、索引和凭据文件读取前后字节不变、ChatGPT token owner 不匹配、凭据缺失及 Unix 符号链接 fail closed。前端合成快照确认两种状态只读显示，且没有切换、删除、编辑、重命名、额度或网络请求。
- `npm run verify-notes` 验证 598 篇笔记；新增状态未访问用户账号/档案、Codex 会话或 CC Switch/Magpie 配置，也未发送 API 请求。
