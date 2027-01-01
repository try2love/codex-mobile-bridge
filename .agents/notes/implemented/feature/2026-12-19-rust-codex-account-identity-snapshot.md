# Agent Note: Rust Codex 活动身份只读快照

Status: implemented

## Problem

Rust Windows 预览能发现并读取 Codex 会话，但概览中的账号身份仍依赖 Python `/api/accounts` 管理服务。继续调用旧账号后端会阻止移除 Python 运行链；把账号信息加进公开网关又会让已登录的远程网页读取本机身份。

## Decision

`bridge-codex` 通过当前 `LocalRuntime` 连接选定 `CODEX_HOME` 下已经存在的 app-server 控制套接字。它读取 `config/read {includeLayers:false}`，合并实际活动 profile，并在活动 provider 是自定义接入时只从配置生成身份；普通 OpenAI provider 才读取 `account/read {refreshToken:false}`。配置在账号读取前后发生变化时失败关闭。Windows x64 在读取后再次核验已连接的 Codex owner；此流程不刷新认证、不启动 daemon、不恢复或激活会话，也不写入配置。

公开给 Tauri 控制台的固定 DTO 仅含 `status`、`kind`、显示名称、原生 ChatGPT 的 email/plan type、活动 profile/provider/model。响应不含原始 RPC、配置、路径、base URL、header、API key、token、owner 标识或账户文件内容。CC Switch/Magpie 活动 provider 只按当前有效 profile 显示，不探测外部服务端，不查询模型目录。

本篇原先的 `accounts({entry:"desktop",action:"list"})` 及同进程 Gateway instance 校验属于早期桌面预览，现已移除，不代表当前命令路径。当前 Tauri 仅通过本机 `codexIdentity` 命令读取只读身份，不要求 Gateway 运行；桌面只读账号行与当前展示边界见[Windows Rust 只读账号预览](../process/2026-12-20-windows-rust-readonly-account-preview.md)和[当前桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。本篇记录的 Gateway 账号投影与测试仅作为历史实现依据，不增加 HTTP `/api/clients` 或公开账号路由。

## Existing decisions reviewed

- [Rust 被动观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：继续只连接现存 socket 并绑定选定 home；本快照仅读配置/账号，不观察、恢复或改写线程。
- [Rust 原生模型目录](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：共享活动 profile/provider 合并及 CC Switch/Magpie fixture；模型目录仍独立读取，不由身份快照触发。
- [Python Direct Codex 退役](../simplification/2026-12-18-python-direct-codex-gateway-retirement.md)：账号生命周期 RPC 仍属未迁移 Python 能力；本快照替换的是概览中的只读身份读取，不重开 Direct 会话或账号 CRUD。
- [Tauri Gateway 总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：本切片只覆盖本机身份展示，不代表账号管理或三平台原生验收完成。

## Alternatives considered

通过 `GET /api/account` 传递完整身份能让 Web 工作台复用 HTTP 调用，但 Gateway 可监听局域网，远程聊天页面也会获得本机账号元数据。[网关的额度入口](2026-12-19-rust-codex-readonly-accounts-route.md)只投影展示字段，Tauri 从本机命令读取身份。

复用完整 Python `/api/accounts` 响应可保留额度、已保存账号和切换 UI，但会继续依赖 Python、携带比身份展示更宽的管理合同，并可能把凭据元数据投影到错误边界；账号 CRUD、额度查询与 profile 切换留待独立 Rust 迁移。

把 email、provider 或 profile 放进现有 `/api/clients` 库存可减少一次命令，但该库存同时供远程网页读取，违反本机身份隔离；因此最初由主窗口的 Tauri action 返回身份。当前 action 直接读取本机 Codex 状态，不再核验或依赖 Gateway instance。

## Consequences

Windows Tauri 概览与账号页通过本机命令显示当前 Codex 登录/provider/profile 摘要；账号页只显示当前活动身份，不把它伪装成已保存账号。CC Switch/Magpie 的 Unicode provider/model/profile 标识可在合成配置中保留，外部配置保持只读。代价是页面不能显示额度、保存账号列表或切换 profile；Codex 未启用、原生 socket 缺失或身份核验失败时只显示不可用，不尝试旧 API。Linux/macOS 的读取仍不具备 Windows x64 同等级 OS owner 证明；写操作仍由各自既有 fail-closed 策略限制。真实 Windows Codex app-server、CC Switch/Magpie 与已安装 Tauri 的端到端行为仍需平台验收后再扩大能力。

## Verification

`bridge-codex::identity` 合成测试覆盖原生 ChatGPT 脱敏、活动 Magpie、CC Switch provider/profile/Unicode model、配置并发变化失败关闭及精确 `refreshToken:false` 请求；早期 `accounts:list` Gateway action 与同进程 instance 校验测试是历史覆盖，不能作为当前 Tauri 架构依据；`tests/accounts-ui.test.cjs` 验证 Tauri 账号页只显示活动身份、隐藏保存/切换控件并清理旧快照。当前本机命令链由[Windows Rust 只读账号预览](../process/2026-12-20-windows-rust-readonly-account-preview.md)记录。合成测试不读取真实账户或凭据，也不构成已安装 Windows/provider 实机验收。
