# Agent Note: Rust Codex 守护进程环境认证读取

Status: implemented

## Problem

OpenAI-compatible Codex provider 可以用 `env_key` 或 `env_http_headers` 指向 Codex 守护进程启动时的秘密。Rust 模型目录此前只能拒绝这类配置，若直接读取 Tauri/Gateway 环境会把错误进程的凭据用于请求，并破坏 CC Switch/Magpie 的 profile 隔离。

## Decision

Windows x64 的 `bridge-platform` 从已核验 Codex daemon 进程读取调用方明确请求的环境变量。读取前后同时核验 daemon PID 创建代次、可执行映像、当前 Windows 用户 SID 和进程存活；只解析有界 UTF-16 环境块中的指定名称，拒绝非法名称、过大块、无效指针、符号链接状态目录和非 x64 进程。Rust 不读取 Tauri/Gateway 自身环境，不把变量名、值或完整环境返回给 API。

`bridge-codex` 先从当前 `config/read` 生效 profile/provider 提取 `env_key`、`env_http_headers` 及必要的 `OPENAI_API_KEY` 名称，再通过 `LocalRuntime::read_verified_environment` 取得快照。模型目录请求完成前再次核验 owner 和环境摘要；期间环境变化则清空模型结果并返回刷新错误。缺少 owner、读取失败或非 Windows x64 时 fail closed。没有 `env_*` 的 profile 继续使用原有受保护 `auth.json` 路径。

本切片只支持模型目录读取，不新增账号切换、凭据导入、配置写入或 Python fallback；环境秘密仅在本机上游请求中短暂使用，响应中不包含秘密。

## Alternatives considered

直接使用 Tauri/Gateway 环境变量实现简单，但不能证明它们由 Codex 启动，可能跨 profile 借用凭据，拒绝。把完整 PEB 环境复制到 Rust 进程会扩大秘密暴露面，拒绝。继续对所有 `env_*` 配置报不支持最安全但无法完成现有 API profile 模型目录兼容，因此仅在 Windows x64 owner proof 完整时开放。

## Testing

- Rust loopback fixture 覆盖 `env_key`、`env_http_headers`、必要 OpenAI key 的 verified snapshot 使用，以及没有 snapshot 时 fail-closed。
- Windows MSVC `cargo check --offline --locked -p bridge-codex --target x86_64-pc-windows-msvc` 通过。
- WSL `bash scripts/cargo-linux.sh test --locked -p bridge-codex catalog::tests::environment_api_profile`：2 项通过；Linux `bridge-platform`/Codex 定向检查通过并保持非 Windows fail-closed。
- 尚未读取真实 Codex daemon 环境，也未把合成上游请求当作真实 CC Switch/Magpie 端到端验收。

## Consequences

Windows Rust 模型目录现在可以安全处理 Codex daemon 继承的 API 环境变量，同时不把 Gateway 环境误当成 Codex 配置。代价是必须连接已运行且 owner 可证明的 Windows x64 daemon；环境变化会让当前目录失效并要求刷新。账号 CRUD、profile 切换、远端/WSL 环境和其他平台仍未迁移。

## Related decisions

- [Rust API 模型目录](2026-12-19-rust-openai-api-model-catalog.md)
- [Codex 活动身份快照](2026-12-19-rust-codex-account-identity-snapshot.md)
- [整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
