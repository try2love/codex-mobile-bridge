# Agent Note: Rust OpenAI-compatible API 模型目录

Status: implemented

## Problem

Rust 会话模型目录只读取 Codex app-server 的原生 `model/list`，而旧 Python 账号模型目录还支持活动 Codex API-key profile 的 OpenAI-compatible `/models` 接口。继续把这类 provider 留给旧 Python 会阻止账号与模型目录运行链迁移；把它并入 Magpie/CC Switch 原生路径又会改变外部工具的配置所有权。

## Decision

共享模型目录读取器对已核验的 `localhost`、`127.0.0.1` 与 `[::1]` 地址禁用代理。系统代理的例外列表可能只含主机名，导致本机认证头发往代理，或令本机目录随代理失效。直连复用原有回环判定，外部 HTTPS 仍使用客户端的代理策略，地址、重定向和响应限制对两者同时生效。

`bridge-codex` 在已核验的 Codex 会话模型目录请求中，先通过现存 app-server 的 `config/read` 解析活动 profile、cwd 和 provider。活动 Magpie 或显式配置 `model_catalog_json` 的 profile 继续只读原生 `model/list`；只有其它自定义 provider，或 OpenAI provider 的账号明确为 `apiKey` 时，才读取当前 profile 的 OpenAI-compatible `/models`。`model_catalog_json` 不可用、原生 Magpie 目录失败或活动 provider 与索引不一致时不会切换目录来源。

API endpoint、认证头、静态 bearer token 和 query 参数只来自当前生效 Codex provider 配置；OpenAI API-key 认证只从所选 `CODEX_HOME/auth.json` 读取 `OPENAI_API_KEY`。客户端不能提交 URL、密钥或任意请求头。`env_key` 与 `env_http_headers` 需要读取 Codex 守护进程启动环境；Windows x64 只在 app-server owner 前后核验成功时读取指定名称，否则明确返回脱敏的目录错误。非 Windows x64 不把 Tauri/Gateway 环境代替 Codex 进程环境。

Codex `config/read` 对未设置的 provider `http_headers`、`env_http_headers`、`query_params` 可返回 JSON `null`。null 与缺失字段都表示该选项未配置；非 null 值仍须通过相应 object 解析和请求边界校验，不能把数组或其它类型强制转换为 Map。

上游只接收 GET 请求，超时 12 秒、响应体最多 1 MiB、拒绝重定向并对认证和连接错误返回固定脱敏文案。解析器兼容 OpenAI `data[].id` 与 CC Switch 原生 `models[].slug`，按原样保留 Unicode/路由模型 ID，过滤 hidden、retired 与非法 ID；推理强度只从白名单能力字段生成。API 目录只返回模型元数据，不返回配置、URL、认证头或密钥。成功请求后重新读取当前 app-server 配置，并对已使用的 `auth.json` 摘要复核；profile 或认证身份变化时清空模型列表并提示刷新。

Session-scoped 原生 API 目录只在用户请求会话模型列表时访问，不启动或恢复线程。只读账号的 API profile 请求按已核验的活动 Codex 默认配置调用相同来源，不需要已存在的会话，也不借用最近会话的项目 override。成功目录可用当前 app-server `model/list` 的匹配 ID 补充可选 reasoning effort；API 列表失败时返回 `modelSource=api`、空目录与固定 `modelError`，不回退原生、Magpie 或默认 GPT 列表。外部目录不做持久缓存。

## Existing decisions reviewed

- [Rust 原生目录只读兼容 CC Switch 与 Magpie](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：仍约束 Magpie 与显式 `model_catalog_json`；本篇只扩展由活动 profile 明确标记的 API 目录来源。
- [本地 CLI 模型目录环境](../feature/2026-10-18-local-cli-daemon-model-environment.md)：不能借用 Gateway 环境查询运行中的 Codex；环境变量认证暂时拒绝，直至 Rust 实现等价的进程身份与启动环境读取。
- [Rust Codex 活动身份快照](2026-12-19-rust-codex-account-identity-snapshot.md)：身份 DTO 仍不包含 API 凭据；模型请求只在受认证的会话目录调用中临时使用本机密钥。
- [Tauri Gateway 总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：本切片迁移模型目录读取，不迁移已保存账号 CRUD、导入或 profile 切换。

## Alternatives considered

所有 profile 一律只用原生 `model/list` 最简单，也能维持旧 CC Switch/Magpie 决策，但会丢失旧 OpenAI-compatible API-key profile 的模型发现。普通原生目录失败后无条件回退供应商 API 可能改变外部管理器目录或掩盖身份错误，因此只有明确的 API profile 进入独立 API 来源。用 Gateway 环境解析 `env_key` 更简单，却可能与另一终端启动的守护进程环境不同，因此当前失败关闭。

## Consequences

Rust Gateway 现在能为活动 API-key profile 提供只读模型候选，同时保留现有 native `ModelSource::Codex` / `Magpie` 行为与路由 ID。新增 `ModelSource::Api` 和可选 `modelError` 不改变旧响应字段；没有模型目录时保留手工模型输入语义。

此切片不实现 API 账号 CRUD、导入/切换或模型目录持久缓存。app-server 启动环境只从 owner-verified Windows x64 Codex 进程读取，其他平台保持显式不可用。它不构成 CC Switch/Magpie Windows Tauri UI 实机验收；真实 provider 与已安装 Tauri 链路仍需单独验证。Python API catalog 代码尚未退役。

## Testing

原 Python 模型目录烟测由 `catalog::catalog_smoke::isolated_api_catalog` 接替。测试子进程只继承工具路径与系统启动变量，临时 home 中仅有合成 API 身份和本机地址。它调用指定的 Codex app-server，读取真实生效配置，沿生产目录路径核对两种上游格式的可见模型、GET 路径、认证头、快速模式和脱敏输出。只用配置替身会漏掉原生 config/read 的默认字段与空值。Windows 和 Debian x64 均使用 Codex 0.180.0 执行通过。

Windows 的 `isolated_windows_provider_catalogs_through_account_commands` 使用本机目录文件的独立副本，通过原版账号动作验证 CC Switch 和 Magpie 两个来源。测试进程需要较短的临时目录，路径过长时守护进程返回系统错误 10022。原生模型集合、凭据隔离和[桌面与 CLI 归属](2026-12-20-rust-tauri-codex-session-create.md)分别核对。

Debian 扩大回归中，4 项 Codex 回环目录测试失败。将进程代理指向不可用的本机端口并仅豁免 localhost 后，目录读取器超时，另一个夹具仍在等待请求。回归用例在子进程隔离该代理设置，要求原服务收到认证头和查询参数并拒绝跳转。Codex 夹具限制等待连接的时间，避免请求未送达时无限等待。

`bridge-codex` 定向测试覆盖 OpenAI 与 CC Switch payload、Unicode 路由 ID、reasoning efforts、secret redaction、`auth.json` symlink 拒绝、上游认证头、query 编码、重定向拒绝、响应体大小、超时、profile 变化后丢弃结果，以及 Magpie/CC Switch 保持原生目录。测试仅在 loopback 使用合成 HTTP fixture，不连接真实 provider、Codex daemon 或用户会话；通过 Rust 编译和合成测试不等于 Windows Tauri/provider 实机验收。
