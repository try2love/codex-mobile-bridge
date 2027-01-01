# 开发架构与修改导航

本分支的运行入口是 Rust 工作区、Tauri 控制台和原版网页资源。按功能、客户端、操作系统定位实现。迁移前的目录与行为可在 [ARCHITECTURE.md](../../ARCHITECTURE.md) 对照。[运行链切换](../../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md)

> 当前桌面 UI 约束：Tauri 复用现有 desktop/ 与 web/ 前端；迁移期新增的 Rust 专用概览卡片与客户端安装页面已撤回。Tauri 模式仅禁用旧页面的 Gateway 启停、端口修改与工作台跳转，不增加提示或新控件。后文涉及被撤回卡片/页面的描述记录的是后端能力或先前预览，不代表当前界面已接入。详见[复用现有桌面界面](../../.agents/notes/implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)。

## Rust 客户端预览

Windows Hosted Codex 的当前施工使用原 App 持有的同一 stdio writer，来源、进程链和私有目录经 OS 核验后才连接。Tauri 显式 `codexSessionResume({thread,activate:true})` 按索引来源选择：Desktop 只接入已加载的 Hosted 线程，不发送原生 `thread/resume`；CLI/IDE 保持原生 socket 恢复。默认账号列表、模型详情、额度及资料诊断也绑定 Hosted，不能读取另一个 CLI daemon；会话模型与 Skill 目录遵从索引来源，Linux CLI 账号读取保留原生服务路径。被动状态不启动运行时。`codexSessionDetach({thread})` 只关闭 Bridge 的 Hosted 连接，共享 App 订阅不进入 CLI 挂起列表。原版初始化已接冷启动及现成连接复用，默认开关只登记或撤销后续普通启动；缺少 Hosted 证明的运行中 App 仍须先正常退出。官方 App 独立副本已验证菜单退出、审批和二次冷恢复，真实账号与已有安装原位升级单独验收，详见[Hosted stdio 迁移](../../.agents/notes/proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。

macOS Rust/Tauri 候选通过 `npm run build:mac:rust` 组装未签名 `.app` ZIP；正式签名、DMG、安装器、更新器和真实 macOS 会话验收尚未切换。详见[macOS Rust/Tauri 候选](../macos-rust.md)。

本机显式恢复的 Codex live session 已接入有界类型化 turn/item 事件归约：仅接受匹配 thread 的只读通知，server request、未知字段和超限文本丢弃；归约只唤醒授权快照读取，不把原始 JSON-RPC 或审批内容发给网页。断线与广播落后仍通过 owner 核验的 `thread/read` 恢复，当前不是持久化 timeline delta 或 event replay。详见[类型化时间线事件归约](../../.agents/notes/implemented/architecture/2026-12-19-rust-codex-typed-timeline-deltas.md)。

Linux `bridge-cli` Gateway 还提供兼容旧入口的已认证 `GET /api/accounts` 活动身份只读 envelope：将当前身份映射为至多一个稳定、脱敏的只读 `accounts` row，并返回同一 `current`；该 route 不读取保存账号、不切换、不导入、不查询额度。Tauri 本机账号页另对旧 Bridge 私有保存档案调用精确 ID storage reader，只返回本地凭据结构核验状态，不返回凭据正文、访问在线额度或切换账号；不读取 CC Switch/Magpie 配置。`entry` 仅支持本机 Desktop；网关只接受 `resetForecast=1` 或 `resetForecast=refresh`。原版账号页的[公开重置动态](../../.agents/notes/implemented/feature/2026-12-29-rust-account-reset-outlook.md)由用户显式开启。详见[只读账号活动身份端点](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-readonly-accounts-route.md)、[只读账号行映射](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-readonly-account-row.md)、[Tauri 已保存凭据结构状态](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-saved-credential-status.md)和[Rust ChatGPT 保存凭据读取器](../../.agents/notes/implemented/feature/2026-12-20-rust-storage-saved-chatgpt-credential-reader.md)。

Linux `bridge-cli` 的本机 `GET /api/health` 是未登录的 loopback 状态探针，仅接受精确 Host、无 Origin 的本机请求，返回服务标识和当前 instanceId；它不创建会话、不读取凭据，也不替代 `/api/auth`。

Linux `bridge-cli` Gateway 兼容现有工作台的本机 `git-status` 与 `git-diff` GET 路由：路径只从已核验 session cwd 派生，Git 调用只读、参数化且有界，拒绝路径逃逸和符号链接；暂存、提交、远端 Git 操作仍未开放。详见[Rust 本机工作区 Git 状态与差异读取](../../.agents/notes/implemented/feature/2026-12-20-rust-local-git-status-and-diff.md)。

Codex 历史的[文件审阅](../../.agents/notes/implemented/feature/2026-12-29-rust-codex-recorded-file-review.md)复用原版已完成轮次的页脚、文件列表和补丁查看器。普通历史仅传统计，选中文件后再按版本和序号读取已保存补丁，每片最多 16,000 个 Unicode 码点。读取不打开工作区文件、不激活线程，也不增加控制权限。受管助手只接受当前修订 16。

旧 Python 导航记录历史设计。当前运行入口见[运行链切换](../../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md)。原本机 `codex-ipc`、`ipcPath` 与 Python Direct CLI 路由均已退役。SSH 和远端 HostId 通过已核验的独立助手执行。参见[连接范围](../../.agents/notes/implemented/simplification/2026-12-17-codex-desktop-retire-legacy-local-ipc.md)与[旧 API 退役](../../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-remove-legacy-api-response.md)。

Rust Direct Codex 只连接已经运行的新版 `app-server-control.sock`，连接失败不启动 daemon；旧 `app-server.pid` 不参与 Rust owner 核验。Hosted Codex 的共享 session adapter 现要求显式注入 owner client，CLI 账号 runtime 不再携带 Direct session state。Rust 会话在 `access.gateway` 中标明来源，Web 只接受这类响应中逐项声明的 CLI 能力；缺少该标记的旧 Python CLI 缓存保持只读。单一路径与 owner 不变量见[旧连接回退退役记录](../../.agents/notes/implemented/simplification/2026-12-17-codex-direct-connection-retire-legacy-fallback.md)、[Python Direct Codex 退役记录](../../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-gateway-retirement.md)与[session runtime 隔离](../../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-session-runtime-separation.md)。

新入口是根 Cargo 工作区。Linux 的 `bridge-cli` 用 Ratatui 控制台管理独立 Rust Gateway 服务；首次配置可输入 Codex 目录、端口和本机私网地址，字段支持前后切换。CLI 离开终端后服务继续运行，再次启动 CLI 通过固定文件锁和 pidfd 安全接管，只有 CLI 界面确认才停止服务，不提供 `serve` 子命令或本机 Unix socket；`Ctrl+C` 与终端 `SIGHUP` 都只退出交互控制台。Windows、macOS 与 Linux 的 Tauri 桌面不链接或启动 Gateway、不绑定 HTTP、不使用 Bridge 命名管道或 Unix socket，桌面关闭即结束整个程序；Windows Tauri 的 HostId 绑定 SSH helper 现含只读读取及 typed send/stop Rust actions，但 send/stop 尚无可见 UI 调用方或真实远端验收。手机和 Web 工作台仅由 Linux CLI Gateway 提供。桌面边界见[Tauri 桌面仅作本机命令宿主](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-command-host.md)与[Tauri SSH helper 读取架构](../../.agents/notes/implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)，Linux CLI 服务生命周期见[桌面退出与无套接字 CLI 服务控制决定](../../.agents/notes/implemented/architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)和[CLI 挂断与 Bridge IPC 架构护栏](../../.agents/notes/implemented/architecture/2026-12-19-rust-cli-hangup-and-bridge-ipc-guard.md)；独立桌面 worker 记录仅作历史参考。

Windows Tauri 只启动本机命令宿主，不启动 Gateway 服务；受管 HostId 的 SSH helper 提供远端列表/历史/observe，并另有尚未接入可见 UI 的 typed send/stop action；helper 首次部署/升级需明确确认，真实远端写入仍未验收。Linux 服务生命周期仅由 `bridge-cli` 交互控制。

Windows Tauri 复用原版 DeepSeek Harness 的「官方 Web」面板。配置操作沿用[停止态核验](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-harness-stop-state-config.md)。[本机生命周期](../../.agents/notes/implemented/feature/2026-12-28-tauri-harness-web.md)由 `rust/desktop/src/harness/web.rs` 绑定本次确认和独立窗口，`rust/platform/src/harness/web.rs` 管理子进程与监听归属。macOS 和 Linux 桌面在进程身份未知时拒绝保存。

Windows Tauri“客户端与接入”页另有无参数 typed `client_install_snapshot` 只读命令，仅检查常见本机路径中的 Codex、Claude Desktop 和 DeepSeek Harness 可执行文件，并显示发现路径；它不读注册表/WindowsApps、进程、账号、配置、凭据、会话或历史，也不启动客户端。路径是安装候选，不是签名或运行状态证明；Store/MSIX、自定义目录可能未列出。macOS/Linux 明确返回 unavailable，未接入旧 `clients()` 管理页。详见[Windows Tauri 本机客户端安装清单](../../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-windows-client-install-snapshot.md)。

Tauri bundle identifier 与 Rust profile namespace 分离：Rust `Directory` 固定在 `local_data_dir()/org.codexmobilebridge.rust.preview/rust-gateway`，正式 bundle identity 变化不会重定位 Rust 配置、DPAPI 文件、Journal 或 targets。Windows 候选打包从正式 `package.json` 注入产品 identifier/version，桌面 `update.current` 快照也使用 package 产品版本；Cargo crate 与 remote helper 版本保持独立。这不代表正式签名安装器/更新链或其它平台身份/打包已切换。具体 manifest 与事务兼容见[Windows Rust 候选产品元数据](../../.agents/notes/implemented/process/2026-12-22-windows-rust-package-metadata-versions.md)、[Rust/Tauri 正式产品身份提案](../../.agents/notes/proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)与[Windows Electron Profile 到 Rust 资料迁移](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-profile-migration.md)。

`bridge-platform::snapshot_processes_for_executable` 是 Windows 专用只读进程身份快照：只接受无 reparse point 的绝对 canonical 可执行映像路径，并返回精确匹配的 PID、创建时间及用户 SID。权限、枚举或身份复核失败都返回错误，非 Windows 返回 `Unsupported`；空列表只表示完整成功扫描后无匹配进程。快照不表示任务空闲，也不提供关闭、终止或重启；后续账号事务必须另行核验任务状态。详见[Windows Codex 只读进程身份快照](../../.agents/notes/implemented/architecture/2026-12-21-windows-codex-process-snapshot.md)。

`bridge-platform::request_codex_normal_quit` 是未接入 Tauri 的 Windows 本机 UI Automation 原语：它要求调用方提供精确 `ProcessSnapshot`，只在该进程唯一可见、非工具、未 cloak 的 `Chrome_WidgetWin_1` 主窗口中查找准确 application menu 和 `退出 Codex` / `Quit Codex` / `退出 ChatGPT` / `Quit ChatGPT` + `Ctrl+Q`；缺菜单时最多打开 File 菜单一次，并对 Quit `Invoke` 只调用一次。返回 `OutcomeUnknown` 时不重放，必须由 `wait_for_exact_process_exit` 单独验证进程退出；该等待也不终止进程。该原语不检查任务/审批空闲、账号、配置写权限或跨进程 writer，不接触 Gateway/Bridge IPC，也不构成真实 Codex 退出验收。详见[Rust Windows Codex UIA 正常退出原语](../../.agents/notes/implemented/architecture/2026-12-21-rust-windows-codex-normal-quit-uia.md)。

`bridge-storage::AccountSwitchJournal` 在私有 SQLite 回执库中预约 UUID 幂等的账号事务，并持久化 target/source 指纹与显式阶段；重复请求绑定冲突会拒绝，`interrupted` 只允许进入恢复分支。它不保存凭据，也不独立授权写入。Windows 原版账号页的[Codex 原生选择与恢复](../../.agents/notes/implemented/feature/2026-12-28-windows-codex-native-selection.md)在上层核验 provider、owner、任务和文件，并在事务全程持有共享初始化锁、复查现有正常退出记录中的全部进程代次。记录不可信或任一原代仍存活时拒绝写入，全部原代退出后保留记录。运行中的 GUI writer 仍需独立接入。状态机见[Rust 账号切换持久回执](../../.agents/notes/implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)。

`bridge-codex::observe_idle_runtime` 只观察已运行且 owner 可核验的 Codex app-server，对完整 loaded-thread 集合做有界双轮检查，并检查线程状态、请求、turn、后台终端和 goal。它不启动 daemon、不创建 Bridge IPC、不提供锁，也不能单独授权账号切换；接入写入前还需要全局事务门禁与持久化 unknown 回执盘点。详见[Rust Codex 全局空闲态只读观察](../../.agents/notes/implemented/architecture/2026-12-21-rust-codex-idle-runtime-observation.md)。

`bridge-desktop::Console` 用一个进程内异步门禁串行化当前 Tauri Codex/Claude 原生写操作、账号事务，以及 Profile、语言和登录启动保存；只读路径不取门禁。账号事务同时检查未决回执，再执行 owner/空闲盘点与不可重放阶段写入。该门禁不跨进程，不能阻断 Codex App 或 CC Switch/Magpie 外部写入，也不能独立证明任务静止。Windows Codex 事务另取共享初始化锁；[受管 CLI 排空](../../.agents/notes/implemented/feature/2026-12-28-windows-codex-account-drain.md)另取 Bridge 维护锁和原生服务锁。各锁的权限与进程核验不能互相替代。详见[Tauri 全局写操作门禁](../../.agents/notes/implemented/architecture/2026-12-21-rust-tauri-global-write-gate.md)与[账号切换持久回执状态机](../../.agents/notes/implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)。

Windows Tauri 概览可按会话显式读取 Codex 本机索引对应的保存历史，采用只读分页，不启动 daemon、不恢复会话或访问 Gateway。历史面板渲染普通文本和 `bridge-codex` 已有界解析的 reasoning、命令、文件变化与工具活动摘要，不展示图片附件、原始 diff、命令/工具参数或未知字段。详见[Tauri 本机 Codex 历史](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-history.md)与[历史活动摘要](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-history-activity.md)；桌面退出及 CLI-only 服务边界见[桌面命令宿主决定](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-command-host.md)。

`codexPreflight` 是 Tauri 本机 Codex 模型目录的只读 admission gate：只观察已存在的原生 app-server，区分 `ready`、`blocked` 和 `unknown`，不启动 daemon、不接受 renderer 路径、不回退 Python。`codexCatalog` 在 `ready` 之外返回空目录和 owner 未核验状态，详见[Codex owner 只读预检](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-codex-owner-preflight.md)。

Windows Tauri 概览还可通过本机 `claudeSessions`/`claudeHistory` 只读扫描当前环境 Claude CLI 项目 JSONL，复用稳定 session ID 和文件变化游标；该卡不启动 Claude 进程、不读取 token、不提供写入或实时事件。用户显式 Resume 并核验同一 live owner 后，可额外显式读取 `claudeSessionModels`，按 session UUID、owner generation、operation UUID 与 ready 状态校验后只读展示清洗过的模型目录，不提供模型选择或写入，也不依赖 Python、Gateway、HTTP 或本机管理 IPC。详见[Tauri 本机 Claude CLI 只读历史](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-readonly-history.md)、[Tauri 本机 Claude CLI 模型目录](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)与[Tauri 桌面仅作本机命令宿主](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-command-host.md)。

Windows Tauri 概览还可在用户显式搜索后只读读取本机 Codex SQLite 索引，支持标题/工作目录搜索、归档过滤和每页 20 条续载；该本机命令不改变 HTTP 或远端 helper 的 `Search` 协议形状，也不启动 app-server。详见[Tauri 本机 Codex 会话索引发现](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-local-session-discovery.md)。

会话列表每行还可显式检查本机运行状态；`codexSessionStatus` 按线程来源只读核验既有原生 socket 或 Hosted 端点的 loaded 元数据，不启动 daemon、resume 或发送写 RPC。响应不含 `proxyGeneration`，owner 标记不授予写权限，缺 socket 与未加载状态分开显示。详见[Tauri 本机 Codex 单会话运行状态](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-status.md)。

本机 Tauri 命令宿主还提供显式 `codexSessionResume`、`codexSessionSend` 和 `codexSessionStop`：恢复必须带 `activate:true` 并重新核验 Codex owner；发送/停止只作用于当前进程中已恢复的 live session，使用 Journal 回执绑定 owner 与请求 UUID，未知结果不自动重放。发送接受纯文本、最多 8 个 Skill 以及可选的项目内 `references`；概览选择器只调用 `workspaceList`/`workspaceInfo`，维护相对 `path`、匹配的 `absolutePath` 和 `scope=project`，引用根目录由已核验 owner 的 cwd 派生，遍历、符号链接/reparse、重复项和超过 10 项都会在回执预约前拒绝，页面不能提交 `root` 或 `cwd`。选择器不提供完整路径输入、preview 或 download，旧 generation 的异步结果会被丢弃。停止要求精确 turn；已恢复会话可通过 `codexSessionApprovals` 读取安全投影，并用 `codexSessionRespond` 回送严格的 native decision/answers。Windows x64 本机 CLI/IDE 还可用 `codexSessionQuestions` 读取投影的异步问题、用 `codexSessionAnswer` 按原生 question ID 回答；active/idle 的 steer/start 和未知结果保护由 live 控制层复用。概览在同一会话卡中提供项目引用、审批允许/拒绝及异步问题回答，不自动重放未知写入。窗口退出会释放 live 连接，不会留下 Gateway 或本机管理 IPC，重新打开必须再次显式恢复。详见[Tauri 本机 Codex live 会话控制](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-live-control.md)、[Tauri 本机 Codex 审批读取与回应](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-approvals.md)、[Tauri 本机 Codex 异步问题读取与回应](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-async-questions.md)、[本机 Codex 审批响应](../../.agents/notes/implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)和[Tauri Codex 项目引用发送契约](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-project-reference-send.md)。

已恢复的本机会话还可用 `codexSessionModelCatalog({thread})` 读取同一 owner 的原生模型目录，并用 `codexSessionModel({thread,model,effort,fastMode})` 发送一次经过 idle/owner 核验的 `thread/settings/update`；只有匹配的原生通知确认才算成功，未知结果不重试。概览在 live 会话卡提供模型与推理强度选择，不复用最近索引会话的全局目录。详见[Tauri 本机 Codex 会话模型设置](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-model-settings.md)。

已明确恢复的本机会话也可由用户显式调用 `codexSessionRename({thread,id,title})` 重命名：标题限 120 个字符、非空且不含控制字符；操作要求完整 Codex owner/runtime/generation 与 `thread/read` identity、idle 核验，再调用 `thread/name/set` 并以 `thread/read` 确认标题。Journal 按 owner 和意图绑定请求，unknown 不会自动重放，概览仅响应用户显式点击。该桌面命令继续只使用 Codex 原生 owner socket，不启动 Gateway 或 Bridge IPC；参见[Tauri 本机 Codex 显式重命名](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-rename.md)。

Windows Tauri 首次初始化会从 Electron `bridge-location.json` 定位旧资料，只迁移受支持的基础 Profile 和 PBKDF2 登录摘要；源文件保持不变并记录摘要，账号、绑定、信任设备、云数据与会话历史不迁移。详见[受控旧 Profile 迁移](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-profile-migration.md)。

完整 Windows Tauri 安装包可管理当前用户登录启动项：启动参数 `--login-startup` 仅让桌面窗口初始隐藏，可从托盘恢复，不启动 Bridge Gateway；开发构建与残缺包不公开该设置。退出窗口或托盘应用仍结束整个 Tauri 进程，Linux Gateway 服务继续仅由 `bridge-cli` 管理。详见[Windows Rust 登录自启动](../../.agents/notes/implemented/feature/2026-12-18-rust-windows-login-startup.md)。

Tauri 的 `zcodeOfficialParseLink` 已接入只读本机 MID 绑定：按旧设置的 `discovered.zcode.dataDirectory`、`zcodePrototype.dataDirectory`、用户 home `.zcode/v2` 顺序读取受信目录中的 `telemetry-state.json`，拒绝 symlink/reparse、超限或身份竞态；只有 SID/MID 与本机记录精确匹配才返回已核验。该切片不读取凭据、不保存链接、不登录 Relay，详见[ZCode 本机 MID 受信读取](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-zcode-local-mid-reader.md)。

ZCode 链接随后可通过 `zcodeOfficialSaveLink`/`zcodeOfficialReadLink` 保存到 Rust 私有资料目录；保存前再次绑定本机 MID，旧 profile 链接只作非破坏性读取候选。链接配置不包含凭据或 Relay 状态，详见[ZCode 官方链接持久化](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-zcode-link-persistence.md)。

`bridge-zcode` 的纯 Rust Relay owner 代次 guard 防止旧连接、KICKED 或断线事件使失效 owner 继续可用，见[owner guard 决定](../../.agents/notes/implemented/architecture/2026-12-22-rust-zcode-relay-owner-guard.md)。

`bridge-zcode` 现另有固定官方 origin 的 owner MID/设备列表/fresh terminal ticket HTTP client、Relay `auth_ack`/matched pairing transport、session bootstrap、本地 workspace bridge identity echo、ChannelClient request/value codec、严格 ACK frame encoder/assembler、sequential 只读 RPC driver 及 Agent V4 hello/initialize 后 owner bind 门禁。驱动允许的方法及客户端 ID 由调用方提供；低层 driver 不等于 Tauri 用户可用会话/history 功能。仅合成 loopback 协议验收，不表示真实官方账号联调，见[HTTP、Relay 与 Channel 编码决定](../../.agents/notes/implemented/architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)。

`bridge-storage` 按系统选择 [Windows DPAPI](../../.agents/notes/implemented/architecture/2026-12-22-rust-storage-windows-zcode-login-file.md)、[Mac 资料容器](../../.agents/notes/implemented/architecture/2026-12-29-rust-macos-zcode-profile-vault.md)或 [Linux Secret Service](../../.agents/notes/implemented/architecture/2026-12-31-linux-zcode-secret-service.md)。`zcodeOfficialAuthStatus` 只返回脱敏资料。`zcodeOfficialPrepare` 只核验本机链接、MID 与登录状态。用户在[原版管理面板](../../.agents/notes/implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)显式连接后，Rust 才读取凭据、取得一次性票据并核验 Relay、工作区和 Agent 归属。

三个平台的桌面登录都打开独立的隐私 WebView。远端窗口只获得 `zcode_login_complete`。Rust 复核顶层返回地址、当前会话记录、一次性流程、链接和存储身份。登录期间拒绝连接和改链。登录完成、取消、连接和保存链接共用写锁。Linux CLI 只负责独立的网关入口。[登录回执围栏](../../.agents/notes/implemented/architecture/2026-12-22-rust-zcode-login-receipt-guard.md) · [隔离 Tauri 登录窗](../../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)

Linux `bridge-cli` Gateway 的认证会话、配对状态和按真实 TCP peer 统计的失败/封禁状态保存在独立资料目录的版本化 SQLite 中；所有 CLI 监听入口共享同一认证账本，当前不信任浏览器转发头。Tauri 桌面不提供设备管理、配对或 IP 服务命令；这些能力仅在 Linux CLI 服务入口迁移。详见[Rust 认证状态与来源 IP 决定](../../.agents/notes/implemented/architecture/2026-12-19-rust-auth-access-state.md)和[Rust 设备传输用量](../../.agents/notes/implemented/feature/2026-12-19-rust-device-transfer-usage.md)。

`bridge-domain` 定义 Codex 会话和操作类型，`bridge-app` 将会话历史读取、模型目录读取、只读状态观察、发现诊断、实时控制与回执分为独立契约。`bridge-codex` 读取本机索引与历史，并在显式恢复后核验 owner、接收限权只读事件；provider-specific `bridge-claude` 被动扫描 Claude CLI 项目 JSONL，提供版本绑定历史游标；Tauri 本机命令只在详情身份 guard 新鲜、认证来源可核验且原生 CLI 可执行时显式启动本机 Claude CLI，并用独立 stream-JSON runtime 发送纯文本或精确中断，不伪装为 Codex `Source`。CLI history HTTP 路由保持只读，不承载该 Tauri live control；进程事件只发 provider-scoped 的 session UUID、owner generation 和有限状态。`bridge-claude` 用 Tokio 管理异步子进程和有界 stdio，但不依赖 Tauri、HTTP 或数据库；操作回执由 `bridge-storage` 保存。`bridge-platform` 枚举可选局域网地址并核验 Claude session registry 进程代际。`bridge-transport` 与 `bridge-remote` 的版本 6 类型化 stdio 协议支持 Hello、List、History、HistoryPage、HistoryDetail、ModelCatalog、Observe、ActiveTurn、DiscoveryDiagnostics 和精确 Stop，并拒绝版本 1–5 helper 帧；Observe 只传递 loaded/provenance/status 白名单，不返回正文、远端 owner 或不稳定 proxy generation。ActiveTurn 只读取已加载 thread 的精确活动 turn，不恢复或激活会话；Stop 仍由目标 helper 重验 owner/turn 并用持久回执禁止未知结果重放。诊断只传递脱敏计数、schema 和目标可读性，不包含路径、host alias 或会话正文。Rust Gateway 仅由 Linux `bridge-cli` 链接；CLI 已从自身安装目录加载并校验 Linux x64 helper，SSH HostId 路由可由 Linux Gateway 使用；WSL helper factory 仍未在 CLI 服务中装配，因此 WSL 路由和 WSL stop 只代表 crate 级实现与合成测试，不是可用服务能力。Windows Tauri 不链接 Gateway；它另提供严格的本机 `cliAccess` WSL Codex 环境只读 action，并在概览中为已登记 WSL target 提供只读 list/history/observe 与精确 stop，不挂载旧 WSL 账号管理 UI，详见[Windows WSL CLI 环境只读发现](../../.agents/notes/implemented/feature/2026-12-21-rust-tauri-wsl-cli-environment-discovery.md)和[当前 Tauri WSL observe/stop](../../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-observe-stop.md)。网页只通过 Linux CLI 提供的 HTTP 业务接口和订阅读取，不直接接触管理端点。详见[Claude CLI 只读历史](../../.agents/notes/implemented/feature/2026-12-19-rust-claude-readonly-history.md)、[Tauri 本机 Claude CLI 会话控制](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)、[受管 SSH 主机登记](../../.agents/notes/implemented/architecture/2026-12-17-rust-managed-ssh-host-registry.md)、[只读远端会话路由](../../.agents/notes/implemented/architecture/2026-12-17-rust-ssh-readonly-gateway.md)、[会话发现诊断](../../.agents/notes/implemented/architecture/2026-12-18-rust-session-discovery-diagnostics.md)和[WSL Codex 精确停止](../../.agents/notes/implemented/feature/2026-12-19-rust-wsl-codex-stop.md)。

v6 helper 新增类型化 `ActiveTurn` 查询，保留已有精确 Stop 帧；旧 v1–v5 helper 不兼容且不会自动升级。WSL ext4 定向测试覆盖活动 turn 查询、精确 stop 路由、未知回执持久性、符号链接拒绝与 owner proof；该证据不等于真实 WSL 会话写入验收。

以下会话 HTTP 描述指 Linux `bridge-cli` 当前承载的 Rust Gateway，或尚未由 CLI 装配的 Gateway crate 契约/独立测试；后者不代表可用路由。Windows、macOS 和 Linux Tauri 桌面不承载 HTTP Gateway，`bridge-desktop` 只提供本机 Tauri 命令，退出即结束程序。

Linux `bridge-cli` 的 Rust Gateway 提供已认证的本机 `GET /api/sessions/{id}/catalog?kind=models`，只读调用所选 Codex home 下已运行的原生 app-server，按生效 profile/provider 获取 CC Switch 或 Magpie 的模型及路由组 ID。Windows Tauri 不承载 HTTP Gateway，但桌面概览的 `codexCatalog` 命令会在本机直接读取最近索引会话的原生目录，不启动 daemon、不恢复会话、不切换 provider，也不读取浏览器传入的凭据或路径。共享聊天现有 Skill 选择器另通过 `GET /api/sessions/{id}/catalog?kind=skills` 只读调用该 home 的 `skills/list`，以会话 cwd 精确筛选原生结果，保留 SHA-256 路径 ID、搜索、分页和最多 8 项已选 Skill；远端 HostId 的 Skill catalog 拒绝且不回退本机。x86_64 Linux CLI 包现随同版本 helper 接入 SSH HostId 的只读列表、历史、模型目录与 observe；资源缺失或摘要错误时仍 fail closed。ARM64、WSL、写入和审批未迁移。设置写入只对明确恢复、核验 owner 且 idle 的本机线程发送一次 `thread/settings/update`，最多等待 5 秒的同 owner 通知确认，未知结果不重放。目录读取与会话写入使用合成及 fake app-server 回归；Magpie Linux x64 有只读实机模型目录 smoke，Windows Tauri 的真实 CC Switch/Magpie owner smoke 尚未完成，账号管理、profile 切换和目录缓存仍未迁移。参见[Tauri 桌面直读 Codex 原生模型目录](../../.agents/notes/implemented/feature/2026-12-20-rust-tauri-native-model-catalog.md)、[原生模型目录只读兼容决定](../../.agents/notes/implemented/architecture/2026-12-17-rust-codex-native-model-catalog.md)、[本机 Rust Skill 目录](../../.agents/notes/implemented/feature/2026-12-17-rust-codex-skill-catalog.md)、[SSH 只读 Gateway 路由](../../.agents/notes/implemented/architecture/2026-12-17-rust-ssh-readonly-gateway.md)、[会话发现诊断](../../.agents/notes/implemented/architecture/2026-12-18-rust-session-discovery-diagnostics.md)与[原生会话模型设置决定](../../.agents/notes/implemented/feature/2026-12-17-rust-codex-live-model-settings.md)。

Linux `bridge-cli` 当前交付的 Rust Gateway 范围见[Linux Rust 预览说明](../linux-rust.md)：本机 Codex 列表、历史文本与变化订阅、Claude CLI 保存历史只读读取，以及 x86_64 包内摘要核验的 SSH HostId 列表/历史/模型目录/observe 读取。Gateway crate 还保留更广的历史/API 原型与合成测试，包括 rollout 分页、活动投影、显式恢复/发送/审批及远端 HostId 路由；这些代码不代表 Windows Tauri 提供 HTTP 服务，ARM64 CLI 仍不含 x64 helper，WSL 与远端写操作未交付。桌面只提供本机 Tauri 命令，退出即结束程序。已保存档案的本地凭据结构状态可只读显示，但账号登录、额度、管理、配置和切换仍未迁移。Linux CLI Gateway 已接入本机有界命令终端并复用原版 UI，也接入移动更新的检查、准备、状态和 Android APK Range 下载，固定发布源、SHA-256、缓存并发和重定向白名单由 Rust 执行；移动事件游标、已读确认、Rust Codex 审批/完成事件和发布提醒快照已接入；本机已核验来源的第三方任务通知、实例入口通知和自动封禁通知由 Rust Gateway 承接；其余第三方事件、云事件中继、附件、云业务、旧资料兼容和 iOS/HarmonyOS 提醒仍在迁移。Windows Tauri 继续保持无 Gateway、无 HTTP 终端能力。详细的 crate 级契约与测试见[rollout 历史续页](../../.agents/notes/implemented/architecture/2026-12-17-rust-codex-rollout-history-pages.md)、[本机 App 创建与项目关联](../../.agents/notes/implemented/architecture/2026-12-17-rust-codex-independent-app-creation.md)、[本机项目选择和信任写入](../../.agents/notes/implemented/architecture/2026-12-17-rust-local-project-selection-and-trust.md)、[被动观察实现记录](../../.agents/notes/implemented/architecture/2026-12-16-rust-codex-passive-observation.md)、[显式恢复、纯文本发送与精确停止](../../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)、[命令与文件审批响应](../../.agents/notes/implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)、[只读远端会话路由](../../.agents/notes/implemented/architecture/2026-12-17-rust-ssh-readonly-gateway.md)、[移动更新运行链](../../.agents/notes/implemented/architecture/2026-12-24-rust-mobile-update-runtime.md)、[迁移提案](../../.agents/notes/proposed/architecture/2026-12-16-rust-tauri-gateway.md)、[Windows 预览替换说明](../windows-rust.md)与[预览验证](../../tests/README.md#rust-客户端预览)。

Rust 历史分页和完整历史现在额外投影安全的 reasoning、command 和 file activity 行，沿用共享 activity wire shape；原始 reasoning `content`、命令/文件原始 diff、metadata 和未知条目不返回。附件、富同步和完整归档的其他条目仍未迁移，详见[分页活动投影](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-reasoning-history-activity.md)、[完整历史摘要](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-full-history-reasoning.md)与[工具活动安全投影](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-tool-activity-history.md)。

Rust Claude CLI 历史现在还合并当前 profile 身份匹配的只读归档；目录 UUID 冲突时活动记录优先，损坏归档以 `archiveIncomplete` 占位展示并阻止详情读取，Windows 不读取归档 transcript。archive/unarchive 写操作保持关闭，详见[Claude 已归档历史只读发现](../../.agents/notes/implemented/feature/2026-12-19-rust-claude-archived-history.md)。

Linux bridge-cli 通过原版 Web 通知设置读取/保存通道与全局/本机 Codex 会话策略，并为明确恢复且 watcher 已接入的本机 Codex 审批/完成事件提供异步第三方投递、目标指纹和持久幂等账本。投递响应与配置受 Gateway 登录、Origin、CSRF 和大小限制保护，Windows Tauri 仍不链接 Gateway 或承载 HTTP。Python manager 的历史扫描、attention、桌面 provider、地址/安全事件、移动 push、云通知及 iOS/HarmonyOS 后台投递仍需迁移；详情见[Rust Gateway 实时第三方通知运行链](../../.agents/notes/implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)。

### 已保存文件审阅

Linux CLI 的[共享文件审阅](../../.agents/notes/implemented/architecture/2026-12-09-shared-agent-conversation.md)在 `history_sync` 内合并同一原生回合的编辑与成功回执。原版会话页脚先取文件名和计数，再用当前摘要的 `key`、`version` 和 `fileIndex` 请求补丁。已核实的历史上下文按行分页。Claude Code、DeepSeek Harness、Antigravity 和 ZCode 本机历史共用这条路径。

### Rust Codex 异步问题回应

Windows x64 的 Tauri 命令和 Linux CLI 本机管理入口从已显式恢复的 Codex CLI/IDE 连接分页读取 `agentMessage.questions`。Windows 使用 `codexSessionQuestions`、`codexSessionSkipQuestion`、`codexSessionAnswer` 三条本机命令。网关按当前登录、原生账号和连接核验答题权限，逐题跳过写入按本机 Codex home、thread、request、question 隔离的 Journal。原版网页通过 `/respond` 提交每道可见题的单一答案。空闲时用 `turn/start`，活动时只用绑定当前回合的 `turn/steer`。最新协议通过 `userMessage.content` 中的答复标记识别已答题。编辑后修订号为空时复核两次完整的问题快照，未知结果禁止自动重放。详见[Rust 异步问题请求与回应决定](../../.agents/notes/implemented/feature/2026-12-19-rust-codex-async-question-response.md)。

### Rust Codex 项目内引用

**历史预览事实，不代表当前能力：** 事务 `20261218-061926-471` 曾将 Windows x64 本机 Codex CLI/IDE 项目文件与目录引用安装到当时的 Rust Gateway 预览；它只读列出项目路径元信息，发送前复核项目相对路径及绝对路径，并沿持久回执绑定的 `turn/start` 文本契约提交，不上传或复制文件。后续工作树另实现了受本机管理权限保护、上限 512 KiB 的本地文本预览；它不构成已安装包验证，也不提供图片/PDF、下载或远端预览。旧 composer 只有在服务端明确提供 `projectReferences` capability 时显示引用入口。该旧预览曾启动 Gateway 且 Gateway 根路由返回 HTTP 200；由于当时没有可核验的 Codex app-server owner，真实会话发送仍未验收。上述 HTTP 与引用链不是当前无 Gateway Tauri 能力；其他平台、SSH/WSL 与普通附件上传仍未迁移。当前 Windows 无 Gateway 安装及退出验收见[无 Gateway 预览记录](../../.agents/notes/implemented/process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)。详情见[Rust Codex 项目引用决定](../../.agents/notes/implemented/feature/2026-12-18-rust-codex-project-file-references.md)。

## 先判断要改什么

本节至“在单个系统上针对性开发”中的 Python 路径只记录迁移前的职责。当前实现以 Rust 工作区、平台说明和实现笔记为准。网关路由在 `rust/gateway/src/api.rs`，Tauri 命令在 `rust/desktop/src/desktop.rs`，目标机助手在 `rust/remote`，客户端调用边界见 [Rust 工作区约束](../../scripts/check-rust-boundaries.cjs)。

| 需求 | 首先查看 | 需要联动时再看 |
| --- | --- | --- |
| Windows 客户端安装路径、进程、启动和退出 | `bridge/platforms/windows/` | `bridge/clients/discovery.py`、`desktop_app.py`、`lifecycle.py` |
| Codex 页内 APP / WSL 应用管理与 Magpie 账号 | `bridge/features/endpoints/`、`bridge/clients/manager.py`、`bridge/platforms/windows/wsl.py` | `web/features/clients/client-navigation.js`、[使用说明](../wsl-codex.md)、[验证记录](windows-wsl-validation.md)；旧 Direct Codex CLI 会话接入已退休 |
| macOS 屏保、辅助功能、Claude 原生助手 | `bridge/platforms/macos/claude.py`、`claude-helper.swift` | `bridge/clients/claude/setup.py` |
| Linux Tauri 生命周期与 CLI 服务 | `rust/desktop/`、`rust/cli/`、`bridge/platforms/linux/` | [Linux Rust 说明](../linux-rust.md)、[Tauri 桌面命令宿主](../../.agents/notes/implemented/architecture/2026-12-20-rust-desktop-command-host.md)、[Linux CLI 服务控制](../../.agents/notes/implemented/architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md) |
| 本机 Linux Codex 权限能力、侧边聊天权限确认 | `bridge/features/sessions/linux_permissions.py`、`linux_side_chat.py` | `bridge/clients/codex/catalog.py`、`web/features/chat/permissions.js` |
| 某个客户端的消息、权限、模型、账号 | `bridge/clients/codex/`、`claude/`、`deepseek/` | `bridge/clients/manager.py`，对应 Web 功能模块 |
| 登录、配对、可信手机 | `bridge/features/auth/` | `bridge/api/httpd.py`，`mobile/` 的原生持久化 |
| Codex 账号切换、API、额度、模型列表 | `bridge/features/accounts/` | `bridge/clients/desktop_app.py`，`web/features/accounts/` |
| 本机 CLI 接入保存、选择与核验 | `bridge/features/accounts/cli_access.py`、`cli_sync.py` | `bridge/clients/claude/cli_session.py`，`web/features/accounts/cli-access.js` |
| Python Gateway 的 Direct Codex CLI 原生接入（已退休） | [退休决定](../../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-gateway-retirement.md)、[runtime 隔离](../../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-session-runtime-separation.md) | `CodexCliRuntime` 仅用于账号事务；`AppServerSessions` 仅供注入式 Hosted owner transport；`features/sessions/store.py` 保留本地 CLI 历史只读；[当前接入边界](../codex-cli.md) |
| 会话历史、审批、计划/目标、侧边聊天 | `bridge/features/sessions/` | `bridge/app/service.py`，`web/features/chat/` |
| 各接入的新建项目、目录浏览与登记 | `bridge/features/sessions/create.py`、`projects.py`、`bridge/clients/manager.py` | `web/shared/project-picker.js`、[新建项目聊天](../project-chats.md) |
| 新建聊天的模型、思考强度与同账号缓存 | `bridge/features/sessions/creation_models.py`、`bridge/features/accounts/models.py` | `web/shared/creation-model-picker.js`；原生首条输入配置仍归各客户端适配器 |
| 共用会话菜单、原生改名与项目、Bridge 显示分类 | `web/features/chat/session-menu.js`、`bridge/features/sessions/organization.py`、`display_metadata.py` | `app/service.py`、`features/endpoints/wsl.py`；`sessions/store.py` 读取原生项目归属 |
| 文件、图片、上传下载、Git | `bridge/features/workspace/` | `web/features/workspace/`、`web/shared/image-viewer.js` |
| 源码高亮、PDF/HTML 预览与全屏、目录返回 | `web/features/workspace/` | `bridge/api/html_preview.py`、`httpd.py`、原生手机导航；[模块约定](../../web/README.md#文件阅读模块) |
| 聊天与 Markdown 文件中的 Mermaid 图表、源码和全屏 | `web/shared/mermaid-*.js`、`markdown.js` | `bridge/api/mermaid_render.py`、中继与 iOS 子页面导航；[模块约定](../../web/README.md#mermaid-preview) |
| Codex 聊天内 visualize 交互图表 | `web/shared/visualize*`、`bridge/features/workspace/visualize.py` | `bridge/api/visualize.py`、`app/service.py`、中继及 Android/iOS 预览导航 |
| Claude 手动额度与成功查询快照 | `bridge/clients/claude/accounts.py` | `web/features/accounts/client-accounts.js`；[决定与边界](../../.agents/notes/implemented/bug-fix/2026-10-12-keychain-access-and-manual-quota.md) |
| 终端会话与命令 | `bridge/features/terminals/manager.py` | `bridge/platforms/windows/terminal.py`、`posix/terminal.py` |
| 通知、后台巡检、事件游标 | `bridge/features/notifications/` | `desktop/features/notifications/`，`mobile/android/`、`mobile/ios/`；[云通知与本地审批](../cloud-relay.md) |
| 局域网、域名、SSH、Tailscale、中继连接 | `bridge/features/network/` | `desktop/features/connections/`，旧独立服务 `relay/`；[hosted/selfhost 加密云接入](../cloud-relay.md) |
| 网关更新或 Codex 更新 | `bridge/features/updates/` | `desktop/features/updates/`、签名与构建脚本 |
| 共享聊天功能、应用切换 | `web/features/chat/`、`web/features/clients/` | `web/shell/` |
| 窄屏、横屏、宽屏分屏 | `web/layouts/` | 工作台自身标签/草稿状态仍归 `web/features/workspace/` |
| 浏览器与手机 App 的差别 | `web/hosts/` | `mobile/shared/web/` 共同注入脚本 |
| Android 原生菜单、返回、下载、通知 | `mobile/android/` | 可选推送壳 `mobile/android-push/` |
| iOS 原生菜单、导航、下载、通知 | `mobile/ios/` | Xcode 的 Sources/Resources 与 `WebScripts.swift` |
| HarmonyOS 实验客户端、离线归档与历史传输 | `mobile/harmony/` | `scripts/prepare-harmony.py`、`mobile/shared/web/`；[能力与验证边界](../../mobile/harmony/README.md) |
| 桌面网关页面与模块排布 | `desktop/shell/`、`desktop/features/` | `desktop/index.html`、`main.cjs`、`preload.cjs` |

## 目录与职责

```text
run.py / desktop.py / stop.py     稳定的命令入口
bridge/
  app/                           启停、主服务与功能组装
  api/                           HTTP 路由、请求校验、固定静态资源路由
  features/                      共享业务规则
    auth/ accounts/ sessions/ workspace/ terminals/
    notifications/ network/ updates/
  clients/                       客户端协议与数据格式
    codex/ claude/ deepseek/
    manager.py                   多客户端配置、读请求合并与写操作记录
    discovery.py                 合并安装、登录、能力与运行状态
    desktop_app.py / lifecycle.py 归属核验与安全启停协调
  platforms/                     与操作系统直接交互
    windows/ macos/ linux/ posix/
  resources.py                   源码/冻结运行时的资源定位
web/                             Web 与手机共享聊天界面
  shell/ features/ shared/        共享功能与页面组织
  hosts/                         browser / iOS / Android 宿主适配
  layouts/                       紧凑 / 中等 / 宽屏与容器分屏
desktop/                         桌面网关外壳及功能页面
mobile/
  ios/ android/                  各平台原生壳、扫码、通知、下载
  shared/web/                    两端共用、随 App 打包的注入脚本
  android-push/                  Android 可选推送构建配置
relay/                           独立中继服务及管理页面
scripts/                         测试、构建、验证和受控烟测入口
tests/                           Python 与 Node 回归；browser/ 单列浏览器夹具
```

`features/` 回答“业务允许做什么”；`clients/` 回答“怎样与某个客户端交换状态和命令”；`platforms/` 回答“这个系统如何发现、启动、退出或通信”。具体平台模块不得反向导入 `clients`、`features` 或 `app`。平台目录中的 `AGENTS.md` 会给在相应系统上工作的 Codex 提供约束。

下面是阅读调用链的示意，省略了模块之间已有的协作依赖：

```mermaid
flowchart TD
  UI[Web / 手机界面] --> HTTP[api: HTTP 与认证边界]
  Desktop[Tauri 桌面本机命令宿主]
  Cli[Linux bridge-cli 服务] --> Gateway[Rust Gateway]
  Desktop --> App
  HTTP --> Gateway
  Gateway --> App[application: 服务组装与生命周期]
  App --> Features[domain/application: 账号 / 会话 / 文件 / 通知等]
  Gateway --> Clients[providers: Codex / Claude / DeepSeek]
  Features --> Clients
  Clients --> Platforms[platform: Windows / macOS / Linux]
```

## 顺着一个请求阅读

> 本节以下 Python/Electron 路径是迁移期历史导航，仅用于行为对照和未迁移客户端定位；不适用于当前 Rust/Tauri 桌面管理。当前桌面命令宿主边界与 Linux CLI 服务控制以本页顶部的 Rust 导航及对应架构决定为准。

**Python Hosted Codex 会话发送（历史路径）：**`web/shell/app.js` 组织请求，`api/httpd.py` 验证登录与 CSRF，`app/service.py` 解析会话和原桌面 owner，`clients/codex/ipc.py` 发送受限协议消息，`clients/codex/transport.py` 选择本机套接字或 Windows 命名管道。消息/审批规范化在 `features/sessions/model.py`，历史在 `store.py`，时间线在 `timeline.py`。Python Direct Codex CLI 不再进入该服务或 fallback；新 Rust 路径见页面顶部。

**Claude/DSH 会话操作：**共享页面模块 `web/features/clients/desktop-sessions.js` 调用 HTTP，`clients/manager.py` 处理客户端启用状态、并发只读合并及写入记录，再调用对应 `adapter.py`。Claude 的 mailbox 与 `connector.js`、DSH 的 `host.mjs` 是实际连接协议边界。某种模型或权限差异应在其客户端适配器内处理。

**新增 Agent 的共用边界：**消息展示、任务状态、附件预览和文件定位优先复用 `web/features/chat/`、`web/shared/` 与 `bridge/features/` 中的现有功能。ZCode Mac Test 接入也遵循这一边界，模型、Skill、提醒与账号事务见 [共享能力记录](../../.agents/notes/implemented/feature/2026-10-31-zcode-shared-capabilities.md)。适配器转换原生数据、报告已核验能力并执行原生操作；共享组件依据能力与规范化数据工作，不按 Agent 名称复制流程。已有共享任务状态入口是 `renderChatProgress`，规则见 [共用原生任务状态提示](../../.agents/notes/implemented/feature/2026-10-29-shared-chat-progress.md)。尚未核验的原生能力必须保留限制，不能由共享层推测实现。

消息排队、旧版未确认记录恢复和各接入支持范围见 [消息管理](../message-management.md)。

历史首屏与实时控制的拆分、各接入分页能力及本地验证范围见 [历史与控制拆分](history-control-separation.md)。

**扫描与启停：**`clients/discovery.py` 调用选中系统的 `discovery.py` 并补充账号、接入和能力信息；`desktop_app.py`/`lifecycle.py` 保留任务及进程归属规则，平台 `desktop.py` 只执行原生查询或启动退出。展示刷新可以共用一次进程清单；关闭、恢复和账号切换必须重新核验。

**客户端启停交互：**`web/features/clients/client-lifecycle.js` 统一 Web、手机和桌面网关的退出选择；客户端页面负责进度与结果展示。`clients/manager.py` 区分关闭接入、正常退出和明确确认的 Windows 强制退出。强制退出不作为正常退出失败后的自动回退，原生实现仍核验目标身份和当前桌面会话。

**Windows 原生入口：**`platforms/windows/discovery_ext.py` 读取注册安装信息；`session.py` 核验桌面可交互状态；`claude.py` 管理原生助手回执和 profile 发现，`claude-helper.cs` 操作指定窗口；`codex_quit.py` / `codex-quit-helper.cs` 与 `dsh_quit.py` 实现客户端正常退出；`force_exit.py` 负责显式强制退出的进程核验。连接重试、取消和任务规则仍在客户端层，不能移入原生助手。

**历史 Python SSH 工作区：**旧 `app/service.py` 曾通过 `clients/codex/remote.py` 发送 Python 源码到远端；Python Direct Codex SSH 会话 API 现已退休。剩余 Claude/其他迁移代码的源码清单仍须保持可独立执行，但不得据此重建 Direct Codex fallback。

## 在单个系统上针对性开发

以旧 Python 客户端的 Windows 专项修复为例：先阅读 `bridge/platforms/windows/AGENTS.md`，定位历史命名管道、进程发现或窗口助手。Rust/Tauri 桌面管理不使用这些 Bridge IPC；若接口和返回语义不变，只修改对应实现及测试。不要为了本机测试通过，把其他系统实现替换成 Windows 分支，也不要在共享账号/任务流程内新增平台绕过。

如果改变了共享接口，应同步共享调用者及另外两个系统的实现/合约测试。操作系统相同不代表分发渠道、安装目录、架构、客户端版本相同：保留 MSIX、AppImage、符号链接等既有发现与核验逻辑。Linux 当前可以发现 Claude，但自动连接仍为不支持；目录存在不等于三平台能力完全一致。

在不同电脑上基于同一个确认过的提交创建短期专题分支，例如 `fix/windows-client-discovery`、`fix/linux-terminal`。每个提交只做一个明确改变，记录测试平台、客户端版本和限制；回合并时逐项审核共享层的修改。不要维护三份长期分叉的公共业务代码。

## 新增或调整功能时

1. 在上表定位业务目录；先阅读已有请求与状态流，优先复用组件。
2. 若是客户端协议差异，修改对应客户端目录；若是系统调用差异，修改平台目录；HTTP 入口只负责校验与分派。
3. 保留写入结果未知、不自动重放、任务保护、认证/CSRF、原会话 provider/cwd/owner 等规则。
4. 更新对应测试和功能说明。改公开请求格式时，检查桌面、Web、Android/iOS 及中继消费者。
5. 运行范围匹配的测试，再按 [验证说明](../../tests/README.md) 做必要的共同回归。报告静态检查、模拟测试、真实平台测试和打包测试各自的结果。

## 资源与兼容性

- Windows 和 macOS 启动脚本调用 `bridge-desktop`。Linux 使用 `./start-linux.sh` 进入桌面，或用 `./start-linux.sh --cli` 启动网关。配置、请求与数据的现行规则见[运行链切换](../../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md)。
- `web/assets.json` 映射单个文件及按声明顺序组合的资源。`rust/web-assets/build.rs` 生成网页资源，`rust/gateway/src/assets.rs` 控制公开路径。新增资源时核对公开 URL、脚本顺序和固定白名单。
- SSH 和 WSL 助手按目标架构随包交付，运行前核对版本、SHA-256 和目标身份。远端安装与升级需要用户明确确认。[部署契约](../../.agents/notes/implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)
- 桌面复用 `desktop/index.html` 和共享 Web 文件，`rust/desktop/build.rs` 负责资源检查与组装，`rust/desktop/adapter.js` 将原版页面操作转给本机命令。
- 客户端管理页面、顶部切换菜单和底部导航按接入实例 ID 复用，配置内创建的项目与聊天归该实例；详见[共享客户端外壳](../../.agents/notes/implemented/architecture/2026-11-02-shared-client-shell.md)。
- 桌面配置的入口登记、目录冲突及访问校验见 `rust/desktop/src/client_profiles.rs` 和 `rust/storage/src/client_profiles.rs`。客户端只传入经过验证的登记标识。
- 本机 CLI 接入由网关管理。默认 Codex CLI 与 Desktop 共用原始 `CODEX_HOME`；独立 Codex 客户端复用同一 Bridge、账号管理与聊天组件，以入口 ID 隔离配置目录、账号和远程导航（详见[独立客户端管理](../../.agents/notes/implemented/feature/2026-11-02-independent-codex-management.md)），切换使用账号存储与原生配置核验；Claude Code API 凭据保存在网关私有目录，选择时更新原始 Claude 配置目录中的认证环境项，保留该目录的会话历史与其他设置。
- `npm run test:boundaries` 和 `cargo run --locked -p bridge-tools --bin python-residual -- --strict` 分别检查依赖边界及退役运行链。真实客户端和发行包按[验证入口](../../tests/README.md)另行执行。

## 本轮保留的边界

运行依赖由 `scripts/check-rust-boundaries.cjs` 检查。领域层只声明业务约束，应用层按端口调用适配器，Tauri 桌面和网关服务分别持有自己的运行时。

原生会话操作按客户端实现，账号、历史、实时任务和命令回执各自核对来源。写入前验证权限与目标，回执丢失时只允许核对。

SSH 的单条命令和交互终端分别核验目录、授权、输出和进程生命周期。两种模式沿用同一版本化助手。[命令终端](../../.agents/notes/implemented/feature/2026-12-29-rust-ssh-command-terminal.md) · [交互终端](../../.agents/notes/implemented/feature/2026-12-29-rust-ssh-workbench-terminal.md)

初次整理的归档、可比结果与未验证范围见 [目录重组验证记录](refactor-verification.md)；后续 iOS/Android 与宽窄布局区分见 [界面分层验证记录](surface-verification.md)；Windows 分支整合见 [合并验证记录](windows-integration.md)。

后续 Windows/Linux 实测分支的来源、修改边界和本地回归见 [平台验证分支整合记录](platform-validation-integration.md)。

## 四种访问界面的修改边界

“iOS/Android/浏览器”和“紧凑/中等/宽屏”是独立维度，不维护四份聊天业务代码。手机浏览器仍是浏览器宿主；平板和折叠屏中的 App 可以采用宽屏布局。页面尺寸改变时保留现有会话、草稿、标签、阅读位置和用户分屏选择。

- 修改仅 iOS 的行为：从 `mobile/ios/AGENTS.md` 开始；Android 同理。
- 修改两端共同的原生菜单让位或剪贴板脚本：从 `mobile/shared/AGENTS.md` 开始；源码只存一份，两端构建清单都引用它。
- 修改窄屏/宽屏排布：从 `web/layouts/README.md` 开始；不能靠宿主或设备型号判断可用空间。
- 修改浏览器/App 的功能入口差异：从 `web/hosts/README.md` 开始；宿主提示不提供原生权限。

CSS 按有序源清单在内存中组合，保留原公开样式 URL 与级联顺序，不生成打包文件或增加每个片段的 HTTP 请求。缓存按源文件的修改时间和大小失效，编辑源码后仍可刷新验证。共享原生脚本的来源对照见 `mobile/source-map.json`。

Windows Tauri 的通知设置已由 Rust action 接管。它复用原版界面保存并脱敏读取 ntfy、Bark、PushPlus 和命名 Webhook 配置，测试请求使用有界正文、禁止重定向并校验下游响应。移动事件收件箱、聊天监控、入口地址通知和后台投递仍由 Linux `bridge-cli` Gateway 负责，桌面端不启动 Gateway 或 HTTP listener。

Linux CLI 的 [SSH 交互终端](../../.agents/notes/implemented/feature/2026-12-29-rust-ssh-workbench-terminal.md)复用原版工作台，使用摘要核验助手的独立修订 16 通道。登录、已保存 HostId、线程和终端 UUID 逐次绑定，注销、禁用、断线及停服回收 SSH 句柄；不会自动重连远端 shell 或重放输入。Tauri 继续不启动 Gateway。

原版命令面板的 [SSH 单条命令](../../.agents/notes/implemented/feature/2026-12-29-rust-ssh-command-terminal.md)使用同一管理授权和修订 16 通道，命令摘要、目录、退出码和输出游标独立核验。PTY 与命令句柄互不接受对方的操作；执行器与本机 Gateway 共用，停止响应只传浏览器尚未读取的输出。
