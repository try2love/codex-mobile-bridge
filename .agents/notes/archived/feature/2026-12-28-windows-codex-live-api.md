# Agent Note: Windows 共享 Codex 服务的同路由 API 切换

Status: implemented
Archived: 2026-12-30

更换路由或登录方式时，原版账号页使用单独的正常退出确认。见[共享服务正常退出](2026-12-28-windows-codex-account-drain.md)。

## Problem

原版账号页可以在 CLI 服务仍运行时切换同一路由下的 API 登录。单独改变文件会留下旧的原生认证缓存。服务切换中断时，重新提交还有可能覆盖用户在其他客户端完成的修改。

## Decision

Windows 默认目录已有 Bridge 选择、桌面与其他 CLI 均关闭、受管服务身份可核验、目标模型及两条提供商路由完全一致时，原版账号页提供切换确认。宿主绑定本次进程、目录和档案版本，核对空闲任务、文件认证及原生缓存，并拒绝原生环境覆盖。持久化请求及进程代次后只发送一次 `account/login/start`。原位核对缓存和文件。结果未知时按同代读回，原生进程全部关闭后也可按已知文件状态核对。尚未派发与派发后未确认分别由持久阶段判定。

## 当场审计

[停止态切换](2026-12-28-windows-codex-native-selection.md)与[旧档案](2026-12-28-windows-codex-saved-selection.md)提供文件和选择边界。[回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)、[全局写锁](../architecture/2026-12-21-rust-tauri-global-write-gate.md)和[只读预检](2026-12-22-rust-tauri-account-switch-preflight.md)约束写入时机。[本地 CLI 同步](2026-10-14-local-cli-account-sync.md)与[受管登录核验](../bug-fix/2026-11-10-managed-cli-auth-sync.md)要求核对原生结果。[共享服务排空](../bug-fix/2026-11-17-confirmed-shared-daemon-account-switch.md)、[桌面退出](../architecture/2026-12-21-rust-windows-codex-normal-quit-uia.md)及独立配置各有操作边界。其他平台和客户端各自管理登录。活跃提案与否决记录没有取代本决定的实现。整体范围见[迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

当前导出的 `accountSession/list` 只提供 ChatGPT 登录、工作区与活动 session 身份，API key 不在这组凭据身份中。`server/diagnostics` 只有进程与计数信息；两者都不提供本决定要求的原生密钥缓存等值证明。当前 `ClientRequest` 的 197 个方法仍不包含 `getAuthStatus`。公开文档与本机 schema 需要同时核对，不能将新版文档中的方法名或账号类型当作缓存证明。

每次先停止服务便于沿用文件事务，却会断开其他空闲客户端。直接替换登录文件改动更小，已运行的服务仍可能向模型端点发送旧的凭据。

## Testing

Windows x64 的 `bridge-desktop` 测试二进制以短路径 `TEMP` 运行 `native::codex --include-ignored --test-threads=1`，8 项通过。隔离 Codex 0.180.0 在同一代进程内双向切换私有 API 和旧档案，核对当前原生缓存及登录文件，确认配置文件未改。覆盖进程换代、不同端点、ChatGPT、Bridge 未决工作、重复确认，及登录写入后中断和重开 Bridge 后只读核对。开发机上的无关进程由测试替身隔离，真实 Socket、服务、文件和原生任务读取保留。`node --test tests/accounts-ui.test.cjs` 的 89 项通过，覆盖同路由卡片、取消及原版确认请求。

## Consequences

最新协议核对发现，`accounts/live_api.rs` 的缓存核验仍调用 `getAuthStatus`，该方法不在本机 Codex `0.180.0` 当前导出的 `ClientRequest` 中。现有原生测试通过只证明该二进制仍接受请求，不代表只适配当前协议的要求已完成。迁移必须保留认证、文件、owner 与空闲核验，当前 `account/read` 的账号类型不能单独替代密钥等值证明。此余项与原生采样的同类调用一并记录在[运行时及协议审计](../process/2026-12-19-python-runtime-residual-audit.md)。

同版本官方源码的 [`get_account`](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/src/request_processors/account_processor/workspace_routing.rs#L267)读取认证缓存。其 [`refresh_token_with_reason`](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/login/src/auth/manager.rs#L3708)在已有 API 登录时于重载存储之前返回，因此 `account/read` 的 `refreshToken: true` 也不是 API 密钥重载证明。另起 `codex login status` 能检查当前文件的原生解析，却不能证明既有服务使用相同密钥；不得将该命令作为生产缓存核验的替代。

同地址与模型可继续使用既有 CLI 服务，变更配置、切换官方认证以及桌面正在运行时的操作仍有各自的生命周期条件。只读空闲观测无法阻止外部客户端立即派发任务。原生认证写入采用运行时生成的 JSON 字节格式，升级原生服务时需重验未知结果和回读。
