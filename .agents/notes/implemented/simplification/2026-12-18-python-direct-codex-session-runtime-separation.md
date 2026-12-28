# Agent Note: 剥离 Python Direct Codex 会话连接 runtime

Status: implemented

## Problem

Python Direct Codex 会话功能已退役，但同一个 `CliSessions` 类仍兼任本机 CLI runtime 容器与 Hosted Codex App 的共享 RPC/session state 基类。Direct 会话回调、`joined`/`attaching`/审批请求状态和 Hosted owner transport 混在同一对象中；账号切换还依赖这些已无生产连接来源的 Direct 状态。继续保留这种组合，会让新 Hosted 连接看起来仍依赖旧 Direct 连接器，并保留不再可达的旧 owner 维护路径。

## Decision

把职责拆成两个无 fallback 的对象：

- `CodexCliRuntime` 只持有本机 Codex app-server 客户端，用于账号生命周期 RPC、可用性和 daemon 状态核验；它不提供 Direct 会话 attach、refresh、call 或事件 state API。
- `AppServerSessions` 只实现共享 app-server 事件归并和 session state；构造时必须注入 owner client，不能默认创建 Python `codex app-server proxy`。
- `HostedSessions` 继续使用 `AppServerSessions` 与 `_NativeClient`，保留 Codex App owner 路由；Direct CLI 聊天由 Rust Gateway 唯一接入。
- 删除 Python Bridge 的 Direct CLI state/disconnect callbacks、旧 CLI owner 身份推断、账号切换对 Direct `joined`/`attaching`/`requests` 的依赖，以及无调用者的 `CliScope` 旧整配置 writer。
- HTTP 不保留已退役 Direct 写入口的专用状态码或错误码；旧连接/写入 URL 返回通用 `404`，不连接 Rust、不重放请求、不回退 Python。保存的本机 Direct 历史继续只读。

## Existing decisions reviewed

- [Python Direct Codex Gateway 退役](2026-12-18-python-direct-codex-gateway-retirement.md)继续约束旧 Direct HTTP、只读历史及不回退 Python；本篇进一步隔离 Hosted 共用代码和账号 runtime。
- [Direct Codex 旧连接回退退役](2026-12-17-codex-direct-connection-retire-legacy-fallback.md)的 Rust 现存 socket、`--sock` 代理和 fail-closed owner 约束保持有效。
- [Rust Codex 被动观察](../architecture/2026-12-16-rust-codex-passive-observation.md)与[显式恢复和文本发送](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)仍是新的 Rust session 生命周期依据。

## Alternatives considered

直接删除所有 `CliSessions` 共用 RPC/state 逻辑会破坏 Hosted Codex App 当前仍使用的 `HostedSessions` 连接，不符合只移除 Direct 旧路径的范围。保留一个既能创建本机 Python proxy 又承载 Hosted owner state 的基类，会继续模糊已退役 Direct 与新 Hosted 连接边界，因此改为窄 CLI runtime 加显式注入的共享 adapter。

旧 Direct HTTP URL 保留专用 `410` 能更清楚地提示客户端迁移，但这仍维护旧 API 错误契约，与不兼容目标冲突；最新选择是移除专用响应并返回通用 `404`，见[旧 API 兼容响应移除](2026-12-18-python-direct-codex-remove-legacy-api-response.md)。静默成功或转发到 Rust 会掩盖客户端状态且可能造成重复写入，因此不采用。

## Consequences

Python Direct Codex Gateway 不再有可连接或恢复会话的 session proxy 对象；账号管理仍可显式访问原生 app-server 完成账号事务，这不授予聊天 owner 或写权限。Hosted Codex、VS Code/IDE 和 Claude 的独立路径不受影响。当前 Rust Direct 链仍只连接已存在控制套接字，旧路径不会因 Rust 能力缺失而回退。

## Verification

已运行 `python -m unittest test_codex_cli_session test_cli_proxy_recovery test_cli_sync test_accounts test_desktop_idle test_desktop_runtime_accounts test_hosted_desktop test_hosted_permissions test_cli_bridge_integration`（`PYTHONPATH=tests`）：256 项通过，4 项跳过。另运行 `python -m unittest test_cli_remote_home test_cli_installed_runtime test_cli_notifications test_codex_profiles test_draft_identity test_client_scan test_model_directory_sync`：72 项通过。测试覆盖 Hosted RPC/session state、Direct retirement contract、账号切换和桌面生命周期；未连接真实 Codex socket、用户会话、SSH 或 WSL，也未将模拟测试视作 Windows 安装验收。
