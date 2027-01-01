# Agent Note: 原版 Codex 账号页独立管理本机 API 档案

Status: implemented

## Problem

原生控制端点离线时，读取活动身份不能中断整个账号列表。原版表单需要能独立保存和检查 API，同时不能覆盖旧版档案、受 CC Switch 或 Magpie 管理的配置，也不能把同一条接入写入另一个独立目录。

## Decision

Windows 原版列表另提供[停止态接入切换](2026-12-28-windows-codex-native-selection.md)，显式选择后才修改原生接入。活动档案的编辑和删除受同一回执保护。

Tauri 的 accounts 命令按已核验的入口、目录对象身份和 Rust 私有档案作用域处理 API 档案。原版表单继续使用 `AccountsPanel` 的 addApi、rename、delete、models 入口，不新增页面。Rust 以 `apiArchiveRevision` 作为版本比较字段；每次写入在桌面全局写门禁内重新读取档案、校验入口作用域和期望版本，再原子替换。保存只改变 Rust 私有 API 档案，不切换 Codex 原生 provider、账号或会话；结果不明时不重放。

桌面列表把 Rust API 档案与只读原生身份、旧 Python 档案分开投影。旧索引及凭据继续只读，旧行不能编辑、重命名、删除、切换或查询模型。Rust API 档案仅能在 `apiArchiveRevision` 匹配且行仍绑定同一档案作用域时编辑；ChatGPT/外部活动身份仍遵守原只读详情和 `canSwitch:false` 规则。`models` 和 `details=models` 只在用户点击时访问显式 API 地址，复用共享 `bridge-model-catalog` 的固定脱敏响应、12 秒超时、1 MiB 上限和拒绝重定向规则；API key 不进入 Tauri response、日志、前端状态或模型响应。

API 档案存储在固定 Rust profile 目录中，以入口和目录对象身份生成 scope。Windows 使用当前用户 DPAPI；Unix 使用私有目录和 `0600` 文件。每个档案最多 1000 条、每个文件最多 16 MiB；文件内容绑定 scope、版本和 UUID。地址变化时不能复用旧 key；旧档案、其它独立 Codex 目录和目录替换均 fail closed。即使删除最后一条记录也推进 revision，使旧表单失效。独立 Codex 配置的账号列表和 API 档案使用不同 scope，不共享写入或切换状态。

该切片保持原版界面：只增加内部 API compatibility 数据字段，不增加迁移专属卡片、提示或控件。Tauri 仍不提供 Gateway、HTTP listener、Bridge 管理 IPC 或 Python fallback；Linux `bridge-cli` 的 Gateway 账号 HTTP 合同不因本切片扩展。

## 原版扫描、查模型和导入

主窗口收到 `apiArchiveScan` 后可在原版“扫描本机配置”里选取文件型 Responses API。空路径使用当前入口。其他来源须通过本机绝对路径、已登记目录和保留目录检查，并经原生窗口确认。读取限于同一目录下各自最多 1 MiB 的单链接普通文件 `config.toml` 和 `auth.json`。扫描不会启动运行时或访问上游。自定义地址只用同一提供商的显式 Bearer，官方 API Key 只配对固定官方地址。ChatGPT 登录、环境凭据、额外请求参数、外部管理来源各有自己的授权条件，扫描跳过这些配置。

控制台只保留一组随机候选 ID、来源、文件身份与摘要和目标档案版本。把密钥填回共享编辑器可以复用普通新增动作，但会让页面拿到原生凭据。候选模型请求只接受 ID，显式保存额外接受名称和模型。读取、回包与提交前后重取目录、文件和档案证据。源文件替换、旧 ID、身份或版本漂移时要求重扫。相同地址、模型和密钥阻止重复导入。写入沿用全局写锁和档案事务，结果不明不重放。代价是来源变更会使未保存的选择失效，每次操作都需要重新解析本机文件。

## Claude Desktop 和 DeepSeek 的独立档案

原版客户端页通过 `desktopSessions` 的 accounts 操作管理独立档案。Rust 用客户端类型、登记 ID 和经复核的目录对象划分作用域。默认入口使用各自独立的类型作用域。DeepSeek 固定官方 API，Claude 支持 Bearer 与 x-api-key，模型按输入顺序去重。编辑留空密钥仅可复用同地址、同协议的已有值。查询草稿、编辑和删除均校验列表版本，查询返回前复核版本和目录。保存不会改变原生接入，也不复制旧登录信息。模型测试与 Codex 共用仅在测试中编译的上游监听器，逐条检查请求次数、路径和认证头。

## Claude Code CLI 的本机入口

本机 `cliAccess` 复用原版 Claude 面板的 `CliAccessPanel`。Tauri 从宿主的 `CLAUDE_CONFIG_DIR` 或默认目录解析本机入口，目录身份有效时允许打开配置。单独存在的 CLI 目录只提供该面板。与 Desktop 同时存在时复用同一行。目录存在无法证明应用已安装、登录或可以接管。WSL 走独立的 `wslAccounts` 请求，两种来源切换时清空表单和待返回的模型结果。

CLI 档案按目录规范路径和物理身份隔离。保存、重命名、删除和显式探测均要求原修订号。探测使用保存的协议与密钥，只查询模型目录，返回前再核对修订号和目录。旧索引仅展示同目录的名称和类型。沿用[本地 CLI 账号同步](2026-10-14-local-cli-account-sync.md)中 Desktop 与 CLI 的身份边界，保存档案不选择账号、不复制登录凭据。按 Desktop 安装清单决定是否显示 CLI 表单会漏掉仅有命令行配置的电脑。直接信任旧索引的当前项和文件路径又会把旧资料当作执行权限。

## Existing decisions reviewed

[原版 UI](../../implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)、[独立目录](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)、[全局写门禁](../../implemented/architecture/2026-12-21-rust-tauri-global-write-gate.md)分别约束可见入口、目录身份与写入顺序。[活动账号页](../../implemented/feature/2026-12-20-rust-tauri-readonly-codex-account-page.md)、[旧档案](../../implemented/feature/2026-12-20-rust-tauri-readonly-account-archive.md)和[旧凭据](../../implemented/feature/2026-12-21-rust-storage-saved-api-credential-reader.md)继续只读。本篇复用[模型查询](../../implemented/feature/2026-12-19-rust-openai-api-model-catalog.md)的响应校验。[切换回执](../../implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)和 WSL、其他客户端的账号操作各有独立作用域。

## Alternatives considered

原地更新旧账号目录能直接兼容 Python，但索引和密钥分两次提交，两个版本的进程也不共享写锁；因此保持旧档案只读。把保存绑定到在线 owner 可以简化身份展示，但原生服务离线时用户无法保存草稿；因此 API 档案与原生活动身份分离。新增独立 API 页面可以绕开旧面板约束，但会改变用户可见界面；因此复用原版表单，只扩展内部 compatibility 数据。让模型请求复用 Codex 当前 provider 会改变外部配置所有权；因此仅使用档案自身保存的地址和 key，并只在显式点击时查询。

## Consequences

Windows 和 Linux Tauri 现在可以在原生 Codex 控制端点离线时保存、重开、编辑和删除本机 API 档案，并显式查询模型；账号切换、原生 provider 生效、额度、登录和旧档案写入仍不可用。Rust 私有档案增加独立维护的加密/权限存储、scope 计算和 revision CAS 成本，但避免了覆盖旧配置和跨目录串接。地址、目录对象或版本变化会让旧编辑失效，需要用户重新打开表单；异步模型响应必须匹配当前 revision，否则丢弃。

## Verification

Windows x64 和 Debian x64 的 `bridge-desktop` 与 `bridge-codex` 的 `discovery` 测试从账号命令和模拟模型上游验证扫描、地址绑定、文件替换、重复导入、独立目录、重开与原生文件字节。原版表单和只读权限由 `tests/accounts-ui.test.cjs` 核对。其他目录的真实原生确认单独验收。

Windows Cargo workspace、strict Clippy、边界检查和前端桌面测试通过；新增 API archive Rust 集成测试覆盖离线列表、旧档案只读、API CRUD、重开、scope 隔离、目录替换、版本冲突、显式模型查询、上游 secret 脱敏和旧文件字节不变。Windows 定向 Node 回归 `248/248` 通过；完整 `npm run test:desktop` `2478/2489` 通过，11 项按平台条件忽略。WSL ext4 `cargo-linux.sh test --locked --offline -p bridge-storage -p bridge-desktop -p bridge-cli -p bridge-gateway` 全部通过，含 4 项 CLI 交互生命周期测试。

Windows Tauri 候选包已由 `package-rust-windows.ps1` 重新构建，产出 `dist/rust-windows/bridge-desktop-windows-x64.zip`，使用正式产品元数据、无 Gateway 资源和 Linux x64 helper 摘要核验；候选包完成后仍需安装脚本的现场进程树验证。真实用户 API key、真实上游账户和第三方 provider 不作为合成测试的替代证据。

## Risks

目录身份更改会导致原档案不可用。外部配置和运行时活动不能从档案推断；未来若要支持原生 provider 生效或账号切换，必须另立 owner、任务静止、回执和回滚决策。
