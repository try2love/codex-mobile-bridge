# Agent Note: Rust Codex 原生会话模型设置

Status: implemented

## Problem

Rust Gateway 已能只读查询 Codex 当前有效 profile 和模型目录，但旧工作台的模型选择器仍会向 `/api/sessions/{id}/settings` 写入。Rust 目前对该动作返回未实现，且正在运行的会话设置不能被替换成全局 `config.toml` 写入或 Python IPC。

## Decision

Rust Gateway 为已由用户明确恢复、仍由当前 live session 持有的 Codex CLI/IDE 会话实现原生模型设置。它严格解析 `model`、可选 `effort`、可选 `fastMode`，只接受本机 host；写操作继续由既有登录与 CSRF 中间件保护。

写入在 live session 的 operation mutex 下复核 owner、连接 generation、原生进程身份、线程身份和 idle 状态。随后使用同一个 app-server 连接、原线程 cwd 与 provider 读取有效目录，再按用户选择发送一次 `thread/settings/update`。Bridge 不更改 provider、profile、认证或全局配置；目录与设置校验失败时不发送 RPC。未知模型仍允许合法手填 ID；已知模型的非空 effort 列表必须包含所选值。当前 catalog 不开放 Fast，因此 Fast 请求失败关闭。

RPC 确认后最多等待 5 秒的同 owner `thread/settings/updated` 通知；只在通知包含所请求的模型及已提交的可选字段时返回 `confirmed:true`。RPC 已应用但通知未观测到时返回 `applied:true, confirmed:false`。发送后的未知结果返回明确的冲突错误，不重放、不自动恢复线程；`confirmed` 表示在本次请求基线之后观测到同 owner 的目标设置状态，原生通知不带 RPC 因果 ID，因此不声称事务级因果证明。

只有 live 且 idle 的线程暴露 `access.canChangeModel=true`；忙碌、断开或只读历史仍禁止修改。更新沿用现有模型目录端点和会话缓存失效机制。

## Existing decisions reviewed

- [Rust 原生模型目录只读兼容](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：复用同一有效 profile/catalog 与 Unicode ID 约束；本决定仅扩展会话写入，不扩展账号或 profile 管理。
- [Rust Codex live 会话失效](../architecture/2026-12-16-rust-codex-live-invalidation.md)：沿用匹配 thread/generation 的通知过滤和 SSE 失效，不创建另一条公开事件总线。
- [Rust Codex 显式恢复](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)：只操作已有 live session，不因目录或设置请求激活/恢复线程。
- [原生权限切换](2026-10-14-cli-permission-switching.md)：沿用 `thread/settings/update` 原生 RPC 与通知确认边界，不把请求值直接伪装成已同步状态。

## Alternatives considered

通过旧 Python follower IPC 设置可复用现有行为，但会保留被迁移运行时依赖并引入另一套跨进程 owner 语义，因此不采用。直接写 `config.toml` 可以绕开原生 RPC，却会修改全局/profile 配置而非目标线程，因此不采用。仅凭 RPC 响应立即报告同步完成较简单，但无法区分 native state 是否已在监听者中更新，因此不采用。

## Testing

Rust Codex 测试覆盖 Unicode 路由 ID、模型 effort 校验、Fast fail-closed、精确 native RPC 字段、匹配与不匹配通知、同 thread/generation 过滤和未知结果单次发送。Gateway 测试覆盖 CSRF、严格 JSON 输入、本机 host 与明确恢复前置条件。全 crate 回归为 Codex 65 passed/1 ignored、Gateway 49 passed；`account-startup` 与 `desktop-sessions-ui` 前端回归 321 项通过，Clippy、格式、依赖边界和 Note 验证通过。源码已进行 Windows x64 MSVC release 编译和打包；尚未完成安装后的桌面启动、Windows 原生运行时或真实会话写入验收。

## Consequences

旧 Web 模型选择器可复用兼容的 `{model, effort?, fastMode?}` 请求与 `confirmed` 响应。Bridge 不接管 provider、账号或配置文件；RPC 已确认而状态通知缺失时，用户仍可刷新查看，但写入结果不被自动补发。原生通知没有 request ID，外部客户端也能同时修改同一线程，因此 `confirmed` 只能说明本次等待窗口观测到同 owner 的目标状态，不提供跨客户端事务隔离。Fast 当前被目录实现明确禁用，需待真实能力识别迁移后再开启；远程 SSH/WSL 和没有显式 live owner 的会话继续失败关闭。
