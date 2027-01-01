# Agent Note: Rust 原生模型目录只读兼容 CC Switch 与 Magpie

Status: implemented

## Problem

CC Switch 与 Magpie 会管理 Codex 的有效提供商、模型目录和路由组。Rust 已能绑定指定 `CODEX_HOME` 并被动连接现存 app-server，但旧模型目录 API 仍未迁移；仅保留会话索引中的 provider 无法证明目录属于当前生效的配置。

## Supersession

本篇继续约束 Magpie 与显式 `model_catalog_json` 的原生目录路径：它们只读取当前 profile 的 `model/list`，不切换 provider，也不因原生目录失败而换来源。非 Magpie、未配置原生目录的 OpenAI-compatible API profile 另由[Rust API 模型目录](../feature/2026-12-19-rust-openai-api-model-catalog.md)处理；该独立路径不会覆盖或回退本篇约束的原生目录。

## Decision

按当前 Codex 原生 `model/list` 响应区分目录行标识 `id` 和执行者使用的 `model`。原版选择器用后者提交。两者缺一、缺少显示名、描述、隐藏和默认标记、默认推理强度或可选强度列表、混入旧 `visibility` 字段时拒绝整页。读取自定义供应商的 HTTP 模型列表另有格式，不能把其中的单个 ID 当成原生行的两个标识。

会话模型目录通过已认证的 `GET /api/sessions/{id}/catalog?kind=models` 读取；当前 HTTP Gateway 服务入口为 Linux `bridge-cli`，Tauri 桌面不承载该 route。下述 Windows Gateway SSH 路由记录的是早期桌面内嵌 Gateway 预览能力，不表示当前 Tauri 可访问。历史路由中，本机 Gateway 将本机 thread ID 交给 `ModelCatalogReader`；Windows Gateway 的已登记 SSH 路由另经版本化 Rust helper 将受管远端 thread ID 交给目标 `Codex` reader。读取器从目标 Codex 索引取得该线程 cwd 和原 provider，连接指定 home 下现有 app-server socket，并在结束后关闭私有代理；它不启动或恢复线程。SSH HostId 映射、当前版本 4 typed stdio 协议和严格只读边界见[SSH 只读 Gateway 路由](2026-12-17-rust-ssh-readonly-gateway.md)。

模型读取先用该 cwd 请求 `config/read`（`includeLayers:false`），合并实际选中的 profile，再确认当前 provider 与线程索引身份相符。随后仅调用原生 `model/list`，每页请求 100 项、最多读取 10 页、排除隐藏项；分页游标重复、响应结构错误、活动配置无效或 provider 身份变化均失败关闭。有效 Unicode 模型 ID 和路由组 ID 保持原样，隐藏、重复、非法 ID 不进入公开目录。Magpie 来源根据当前生效 provider、目录路径或活动 endpoint 识别，不依据未启用的 provider 表项。

读取不调用 `account/read`，不读写 `auth.json` 或 `config.toml`，不请求模型供应商 API，也不在目录失败时回退到官方或其他 provider。`refresh=true` 不切换路径；当前读取每次直接查询原生目录，暂不落盘目录缓存。

## Existing decisions reviewed

- [Rust 本机 Codex Skill 目录](../feature/2026-12-17-rust-codex-skill-catalog.md)：目录 API 与只读生命周期部分重叠；该篇仅约束本机 `skills/list` 与远端拒绝，不改变模型 catalog、provider 或 SSH 模型路由。
- [Rust Codex 指定 home 代理](2026-12-17-rust-codex-selected-home-proxy.md)：继续显式绑定所选 home；本篇增加其只读目录用途，不改变账号和全局配置所有权。
- [Magpie 外部接入识别](../bug-fix/2026-11-22-active-external-provider-detection.md)：沿用只识别当前生效 profile/provider/endpoint 的边界，不因历史注释或未启用表项误判。
- [CC Switch Unicode 模型 ID](../bug-fix/2026-11-08-unicode-provider-model-ids.md)：保留合法 Unicode ID 和当前线程 owner；不放宽空白、控制字符检查。
- [Magpie 共存策略](../../../../docs/architecture/multi-endpoint-plan.md)：外部路由继续由 Magpie 管理，Bridge 不导入凭据、不替换 provider，也不自动回退。
- [Rust Codex 活动身份快照](../feature/2026-12-19-rust-codex-account-identity-snapshot.md)：复用有效 profile/provider 的合并边界，但只在 Tauri 主窗口 action 显示身份，不调用本目录 API 或外部供应商。

## Alternatives considered

直接解析 `config.toml` 可避免 app-server 往返，但无法代表原生运行时对 profile 与 cwd 的有效配置合并，而且不同平台和用户配置边界会分叉，因此不采用。目录失败后改查普通 HTTP API 可能选择错误凭据或路由，且会把原生目录错误伪装成另一个来源，因此不采用。为目录查询启动或恢复会话可以覆盖更多离线场景，但会违反被动读取边界，因此不采用。

## Testing

使用 Codex 0.180.0 导出的 v2 模型响应核对必填字段，并对照隔离原生进程返回的 12 个模型。合成用例分别改变行标识和执行值，核对隐藏项、旧字段、缺失字段及分页失败。

`bridge-codex` 合成请求测试覆盖 CC Switch 风格的活动 profile/catalog 路由、活动/非活动 Magpie、endpoint 优先级、Unicode 与路由组 ID、隐藏/重复/非法模型、多页游标、错误响应和无 fallback。Gateway API 测试使用 fake `ModelCatalogReader` 检查响应字段、本机 host allowlist、kind 限制、认证和失败关闭。2026-12-17 通过 WSL/Linux x64 重跑目录测试 11 项、Gateway 目录测试 3 项、Codex 模型设置测试 3 项和 Gateway 模型设置测试 2 项，全部通过。

2026-12-17 以当前 Rust `Codex::models` 对授权 Linux x64 主机 `10.17.24.100` 做只读实机烟测：选择索引中 provider 为 Magpie 的会话，只请求 `config/read` 与分页 `model/list`；22 项模型均保留路由标识，当前模型在目录中，app-server socket 调用后仍存活，`fastMode` 继续关闭。测试未读取聊天消息或调用任何写 RPC，临时远端二进制已自动删除。此前 Windows 本机检测到 Magpie 进程、`127.0.0.1:3425` 监听和 Codex 活动 provider `Magpie`；2026-12-17 后续复核仍有 Magpie 进程，但其 PID 当前没有 TCP 监听 socket，因此不将该次检测作为当前服务连通性验收。Windows 未发现 CC Switch 安装项、进程或有效配置。2026-12-17 再次核查授权 Linux 主机：`/usr/bin/cc-switch` 不存在、没有 CC Switch 进程，`~/.local/share/applications/cc-switch-handler.desktop` 是指向缺失二进制的陈旧启动项；`~/.local/share/cc-switch` 仅有 HSTS SQLite 文件，没有活动 profile/catalog。CC Switch 目前只有合成 profile 与 Gateway 夹具覆盖，未完成真实 CC Switch 实机验收。之后以版本 2 `bridge-remote` 对同一授权 SSH 主机直接执行只读 stdio：HostId 登记外的 helper `List` 返回 100 项，从 Magpie thread 读取的 catalog 返回 22 个模型，当前模型在目录中，model ID 字符串原样保留；helper 和新建的私有摘要缓存测试后删除。该直接 helper smoke 不是 Gateway HTTP HostId 路由，也不是 Windows 已安装 Tauri 登录验收。

2026-12-18 以随 Windows x64 预览包提供的 v4 helper 重复进行直接只读 smoke：先用 `Hello` 确认 Linux x86_64/v4，再仅用 `List` 在 100 条索引中选取已存在的 Magpie thread，最后读取原生模型目录，返回 22 个模型且当前模型存在。调用期间不获取或记录 thread ID、标题、cwd 或聊天正文；请求仅触发 `config/read` 和 `model/list`。上传前后 helper SHA 均为 `ec62749fec87a510d3ce36cc3b0b52654230b19abf793916f87e178f806a41ba`，严格核验 SSH host key；临时 helper、manifest 和私有 cursor key 均已删除，精确版本+摘要缓存目录复核不存在。该测试补充了 v4 helper/Magpie 真实读取证据，不验证 Windows Gateway HostId、登录 UI、SSE 或 v4 diagnostics；兼容性烟测流程见[记录](../process/2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)。

## Consequences

Rust 网关可以只读呈现当前 Codex 原生模型目录，CC Switch 的原生 catalog 与 Magpie 路由组无需转换为 Bridge API 模型。目录不可用时用户看到明确错误，Bridge 不擅自换 provider。

CC Switch/Magpie 会话模型设置写入现由[Rust 原生会话设置决定](../feature/2026-12-17-rust-codex-live-model-settings.md)承接；账号管理、profile 切换、目录身份缓存、实际 Windows/WSL 配置与真实服务连通性仍需单独迁移和验证，因此这不是完整兼容验收。目录响应目前不提供长期缓存身份；没有模型目录能力的原生 app-server 也会明确失败。历史 SSH 目录路由曾针对 Windows Tauri 包内的 Linux x64 helper；v2 与 v4 helper 已在授权 SSH 主机直接实测，但 Gateway HTTP HostId 路由仍未实机验证，且当前桌面不再承载该 Gateway。Linux CLI 的 SSH 路由、WSL 及远端模型设置写入仍未接线。
