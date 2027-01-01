# Agent Note: 当前 Codex 协议下的账号事务与建议归属

Status: implemented

## Problem

Codex `0.180.0` 当前导出的协议不包含 `getAuthStatus`。缓存中的具体密钥不能由 `account/read` 的账号类型证明。保留旧请求违反只使用当前协议的要求，将类型读取当作密钥等值证明又会扩大账号写入权限。建议采样还需防止把一个工作区内不同用户的提示词和草稿混在一起。

## Decision

Windows 原版账号页对运行中的受管 CLI 服务统一使用已有的正常退出确认，包括同地址与模型的 API 选择。`ServicePreflight` 只读取当前 `config/read` 和任务状态，不读取缓存凭据，也不提供在线登录写入。退出确认覆盖同一受管服务的全部连接，不声称文件中的某条账号记录能证明运行中的缓存身份。目录、进程代次、原生路由、环境、文件前后快照和即时任务仍逐项核验；维护锁和原进程退出证明成立后，才使用既有停止态文件事务。无法确认退出时不写入，不自动强制退出或重放请求。

旧在线事务若已经可能派发，在原服务仍存在时保留未知结果。只有尚未进入写入阶段且原文件未变的请求可以只读结束。服务退出后才能用已知文件状态恢复；当前账号类型不能证明旧在线写入成功。

Codex 建议采样使用当前 `account/read` 核对 ChatGPT 用户与工作区标识，并把两者纳入账号范围。用户身份按同版本官方解析器从 `id_token` 的 `chatgpt_user_id` 或 `user_id` 读取；工作区仍与访问令牌及文件中的 `account_id` 一致。只接受 `https://chatgpt.com` 和 `NO_CONSTRAINT` 的默认商业后端，不把其它原生路由的令牌发给固定配置端点。文件快照、线程、轮次、连接和原生路由继续在执行前后核验。API 登录没有可用的缓存身份等值证明时拒绝独立采样，不发送旧请求、不改登录，也不借助新进程声称已核对旧缓存。显式提供商凭据已有其配置和环境核验，保留该路径。

`scripts/check-rust-boundaries.cjs` 拒绝 Rust 源码重新出现已移除的凭据导出方法。该静态守卫只证明直接方法引用未重新引入，不代替全部动态分派和其它提供方的协议验收。

## 当场审计

- [同路由 API 切换](../../archived/feature/2026-12-28-windows-codex-live-api.md)的原位写入选择被本决定完整取代。具体路由、文件、未知结果和凭据保密理由由本篇与停止态事务承接；原位实现的历史测试及缓存证明限制保留在封印记录。
- [共享服务正常退出](../../implemented/feature/2026-12-28-windows-codex-account-drain.md)与[停止态文件事务](../../implemented/feature/2026-12-28-windows-codex-native-selection.md)部分重叠，继续承担退出与文件写入，不改变 GUI writer 的验收范围。
- [输入建议设置](../../implemented/feature/2026-12-28-composer-suggestion-settings.md)保留一次授权、独立采样、缓存与原版界面；本决定收窄无法证明归属的 API 登录来源。
- [当前 AI 协议](../../implemented/simplification/2026-12-28-current-ai-protocols.md)与[运行时审计](../../implemented/process/2026-12-19-python-runtime-residual-audit.md)记录协议要求及剩余能力，实施后同步。相关活跃提案与否决笔记没有可提供 API 密钥缓存证明的替代实现；旧 Python 同步和代理笔记只约束旧入口，不授权 Rust 回退。

## Alternatives considered

`account/login/start` 的当前实现保存密钥并重新加载认证缓存，成功回复可以证明一次新登录请求完成，但不能证明派发前的缓存属于所选旧账号，也不能在回执丢失后导出精确缓存供核对。因此不以它维持原位更替。

`accountSession/list` 可以提供 ChatGPT 会话身份，却不列出 API 密钥；`server/diagnostics` 只给进程与计数。另起 `codex login status` 能读取文件，但无法证明既有服务的缓存。保留旧方法能够延续原位更替，却违反当前协议要求，因此不采用。

## Verification

本机完整 Codex `0.180.0` 重新导出的 `ClientRequest` 有 197 个方法，不包含已移除的方法，SHA-256 为 `799647340b5ba7bbf45647feb70795a57c19aa5bf01b6a4793e181ba01eb6f48`。同版本官方 [`get_account`](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/src/request_processors/account_processor/workspace_routing.rs)从缓存取得用户与工作区；[`IdTokenInfo`](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/login/src/token_data.rs)提供用户字段解析依据。认证管理器的 [`refresh_token_with_reason`](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/login/src/auth/manager.rs)在已有 API 登录时于重载存储前返回，`refreshToken: true` 也不能建立 API 密钥缓存等值证明。

Windows 账号定向组 8 项通过、3 项原生专项默认忽略。当前完整 CLI 在短路径隔离目录中另行通过停止态恢复、共享服务排空及同路由退出后三个原生顶层用例。补充的同路由用例再次通过，真实服务仍存活时，已落盘目标文件的旧在线未知回执保持 `Applying`；服务退出后才按已知文件核对完成。原版账号和中英文提示 Node 回归 111 项通过。Windows 受影响 Codex 和桌面包共 362 项通过、19 项原有忽略；Debian Codex、Gateway 和生命周期共 390 项通过、5 项原有忽略，两端相应 all-targets 严格 Clippy、18 包依赖边界、格式及笔记门禁通过。内部自启动夹具不重复计数。

Windows Tauri 候选从归档解包后两轮原版控件和正常退出验证通过，实际产品 `2.2.4`，主进程无监听，既有资料摘要不变；Linux CLI 候选从归档解包后，以真实 Claude Code `2.1.358` 和隔离模型服务完成原版工作台四视口。两包载荷没有 Python/Electron，受影响源码和锁文件与 Linux 构建副本逐字节匹配。候选摘要、平台前提及首轮环境失败分别留在 [Windows 验证](../process/2026-12-23-rust-windows-formal-validation-job.md)和 [Linux 验证](../process/2026-12-23-rust-linux-formal-validation-job.md)。

## Consequences

同路由 API 更替现在也会断开共享 CLI 连接，用户需在成功后重新打开 Codex。API 登录的手动建议在取得当前协议的可靠缓存证明前不可用。ChatGPT 当前身份缺失或原生刷新造成文件变化时拒绝本次操作，需要用户重新读取；不放宽为只比较账号类型。Hosted Desktop、真实授权、签名升级及旧发行链退役仍独立验收。
