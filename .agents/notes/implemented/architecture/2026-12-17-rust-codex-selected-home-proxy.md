# Agent Note: Rust Codex 代理绑定显式数据目录

Status: implemented

## Problem

Codex 桌面和 CLI 可由 CC Switch、Magpie 等外部工具管理模型路由。Rust `LocalRuntime` 已从选定 Codex home 发现可执行程序与现存控制套接字，但 `connect_existing` 启动 `codex app-server proxy` 时没有显式设置 `CODEX_HOME`。当 Bridge 自身环境变量指向其他目录时，代理可能使用错误账号/提供商配置，或因为 `initialize.codexHome` 不同而拒绝已有运行时。

同时，Rust 迁移尚未提供旧 Python 的账号切换或外部提供商管理。现已增加 CC Switch/Magpie 原生模型目录 API 与[原生会话模型设置](../feature/2026-12-17-rust-codex-live-model-settings.md)，但目录缓存身份和真实配置验收仍未完成；仅保留会话 SQLite 中的 `model_provider` 仍不能证明完整兼容，详见[只读目录兼容决定](2026-12-17-rust-codex-native-model-catalog.md)。

## Decision

`AppServerClient::connect` 必须同时接收选定的绝对 Codex home 和现存 socket 路径，启动代理时显式设置 `CODEX_HOME` 为该 home。无效或不存在的 home 在 spawn 前拒绝。连接后继续要求 app-server `initialize.codexHome` 规范化后与选定 home 一致；桌面启动代理的 stdio 实现也继续显式设置 `CODEX_HOME`。

此规则仅绑定原生 Codex 代理的数据目录，不读取、改写或迁移 `config.toml` / `auth.json`。CC Switch/Magpie 配置仍由原生 Codex runtime 解释；Rust 侧账号管理和模型目录迁移完成前，不为这类配置切换账号、导入凭据或自行回退 provider。

## Existing decisions reviewed

- [Codex 被动运行时观察](2026-12-16-rust-codex-passive-observation.md)：继续要求只连接选定 home 下已有控制套接字，不启动 daemon、不恢复 thread；本篇补充代理子进程环境必须跟随该 home。
- [当前生效的 Magpie 外部接入识别](../bug-fix/2026-11-22-active-external-provider-detection.md)：最终账号迁移仍须按有效 profile/provider/endpoint/catalog 识别，未知配置 fail-closed；当前 Rust 尚未实现该识别。
- [CC Switch Unicode 模型 ID](../bug-fix/2026-11-08-unicode-provider-model-ids.md)：未来 Rust 模型目录与会话设置须保留合法 Unicode 路由 ID；代理环境修正不实现模型目录。
- [Rust 原生模型目录只读兼容](2026-12-17-rust-codex-native-model-catalog.md)：在显式 home 代理上实现只读 catalog；对应的线程级设置写入由[原生会话模型设置](../feature/2026-12-17-rust-codex-live-model-settings.md)承接。
- [Rust SSH helper 历史分页](2026-12-17-rust-codex-rollout-history-pages.md)：远端 helper 与本机代理是独立边界，不因本机 home 环境修正扩大远端写权限。

## Alternatives considered

继续继承 Bridge 进程的 `CODEX_HOME` 可以少传一个参数，但 Bridge 可能管理独立资料目录，继承值不能证明目标 owner，也会导致代理和 socket 指向不同 home，因此不采用。通过进程全局 `set_var` 切换环境会影响并发 Gateway 请求并引入竞态，因此只在子进程命令上设置环境变量。

## Testing

假 app-server 子进程通过 `AppServerClient::connect_command` 接收临时合成 home 的 `CODEX_HOME`，并将该值作为 `initialize.codexHome` 返回；`app_server::tests::fake_subprocess_uses_native_websocket_json_rpc_contract_and_never_retries_unknown_results` 验证父端观察到的是指定临时目录。Debian WSL ext4 下该定向 Rust 测试通过，`bridge-codex` 定向 Clippy 通过。旧实现的 `test_magpie.py`（9 项）与 `test_api_catalog.py`（41 项）也通过，证明历史行为对照仍工作，但它们运行的是旧 Python，不是 Rust 实现。

## Consequences

Rust 连接既有 Codex runtime 时不会误继承 Bridge 的全局数据目录，且仍由 initialize home 身份检查拒绝错配。当前原生目录读路径已用 fake app-server 覆盖 `config/read`、分页 `model/list`、Unicode 路由 ID、隐藏/重复/无效模型、失效配置保护与无 fallback；它不证明模型设置写入、账号隔离、Windows/WSL 原生接入或真实 Magpie 连通性。模拟契约不代替真实配置验收。
