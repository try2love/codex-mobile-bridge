# Agent Note: 桌面控制台、网关与远端助手迁移到 Rust

Status: proposed

## Problem

桌面控制入口、网关和动态拼接到远端的 Python 源码共同承担会话和系统规则。一个会话打开超时会牵涉服务、客户端管理器、宿主连接和 SSH。只拆文件无法限制下一次新增依赖。当前决定不让 Tauri 桌面提供 Bridge Gateway：它只执行本机 Tauri 命令，退出即结束整个程序；只有 Linux CLI 提供可在交互界面退出后继续运行的 Gateway 服务，并通过本机文件锁与 pidfd 管理，不建立 Bridge 自有命名管道或 Unix socket。

## Proposal

[云账号网页访问](../../implemented/architecture/2026-12-31-rust-linux-cloud-web.md)由 Linux CLI 管理授权。每个账号对应独立控制连接，网页经 VNT 接入禁用本机管理的 Rust 路由。Windows 桌面继续通过原版界面直接调用本机命令。

[Rust 运行链切换](../../implemented/process/2026-12-30-rust-runtime-cutover.md)已经移除解释器入口、旧测试和构建链。下列验收约束继续用于核对现有运行路径。

Windows 原版默认程序选择由 [Rust 本机路径命令](../../implemented/feature/2026-12-23-rust-windows-default-applications.md)处理。默认客户端和独立档案保留各自页签，Codex 设置页复用路径命令的写锁与变更核验。Harness 插件页显示只读安装状态，Linux 网关的[原生会话订阅](../../implemented/architecture/2026-11-30-gateway-update-subscriptions.md)按绑定与会话共享监听，事件只唤醒已有授权读取。

Linux 网关的[长正文窗口与缓存](../../implemented/bug-fix/2026-12-09-chat-cache-first-screen-and-complete-replies.md)使用当前页面的 Unicode 分片和摘要提示。源码测试、真实 HTTP 浏览器和服务发布包分别验证，不能将回环夹具当作原生客户端或手机实机证据。

Codex 的[已保存文件审阅](../../implemented/feature/2026-12-29-rust-codex-recorded-file-review.md)通过原版轮次页脚打开。Rust 从原活动的签名游标读取选定文件补丁，明确完成的轮次才产生 recorded 摘要。统计不授权工作区读取，受管助手只接受当前修订 16。跨平台交付和原有业务能力仍按本篇核验。

Windows x64 的[本机 Claude Desktop](../../implemented/feature/2026-12-29-windows-claude-desktop-control.md)复用原版客户端页和连接器。初始化前核验开发者设置和原生信任，历史读取、显式继续与创建分别授权。会话命令按来源区分 Desktop、CLI 与受管目标。Windows 夹具和独立安装验收之外，仍需核对真实 Claude 应用以及其他平台的原生接入。

原版工作台的 [Codex 子智能体面板](../../implemented/feature/2026-12-28-rust-codex-subagent-history.md)依赖保存的派生关系。Rust 在父会话所属的本机或受管助手内验证任务树和每次详情请求。客户端只提交主机、父线程和可选子线程标识。子线程不加入普通会话索引，不能借详情读取获得工作区、图片、恢复或写入权限。验收覆盖错根、循环、归档、远端同号、历史上限、原版面板和过期助手。

Harness 复用[技能菜单](../../implemented/simplification/2026-12-24-command-menu-skills.md)与当前插件的会话目录。按需读取、显示与发送分别核验登录和原执行者。仅接受本次会话可由用户调用的唯一名称，发送前重读，调用文本交给原插件组装。插件清单只供展示。验收要覆盖目录变更、伪造名称、重复发送、计划模式和附件共存。

Linux CLI 在[显式继续的 Harness 会话](../../implemented/feature/2026-10-28-dsh-generic-plugin-binding.md)上复用[原生上下文与后台任务](../../implemented/feature/2026-11-01-native-context-and-background-controls.md)和[改名菜单](../../implemented/feature/2026-11-04-native-session-renames.md)。仅按需读取任务列表。停止任务须在原插件重新找到属于该会话的运行项。改名要从同一账号和目录核对新标题。压缩需空闲和当前插件的专用能力，禁止向模型发送代替命令的文本。

各工具的原生接入遵循[当前 AI 协议](../../implemented/simplification/2026-12-28-current-ai-protocols.md)。Windows 桌面的[受管 Claude 控制](../../implemented/feature/2026-12-28-tauri-claude-remote-control.md)通过修订 16 的助手在目标机核验标题、模型、思考强度、[Skill 选择](../../implemented/feature/2026-12-29-rust-claude-skills.md)和原生压缩。Linux 网关的 SSH 历史读取权限独立。

Claude Code 的[上下文操作](../../implemented/feature/2026-11-01-native-context-and-background-controls.md)沿用原版工作台入口。本机、WSL、SSH 和 Linux CLI 管理页共用原执行者的内置命令检查。提交后立即释放写入门禁，等同一会话的手动压缩边界与成功结果确认完成。持久回执只记录提交结果，缺失确认时禁止自动重发。历史用量只取主线最近一次模型输入和缓存，跨过压缩边界后等待下一次测量。

Claude Code 的[原生改名](../../implemented/feature/2026-11-04-native-session-renames.md)沿用原版会话菜单。Windows 本机命令、受管 WSL 与 SSH 控制通道、Linux CLI 回环管理页共用已接入进程的改名控制请求。初始化必须公布改名能力。原生成功回执可以没有正文，须在同一档案、工作目录和历史文件核对持久标题。重复请求仅查询回执，未知写入禁止更换操作编号重发。历史读取及网关 SSH 只读入口保持只读。

Windows Tauri 的[本机 Claude 目录](../../implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)和 Linux 管理页共用当前原生执行者的模型选择与回读。桌面用会话 UUID、运行代次、档案和目录摘要核验本机命令，操作结果与已有会话回执一同保存。复用已有接口能避免把本机权限传给远端助手或新增一套界面。切换前后分别核对原生设置和下一轮实际发送的模型，区分计划模式的自动升级。

Linux 回环管理页沿用[原版 Claude 会话控制](../../implemented/feature/2026-12-28-rust-linux-claude-session-control.md)的模型面板。目录和写入共用当前空闲进程，切换前重查目录、默认别名和生效设置。仅接受同一次登录和会话修订签发的选择。设置与发送、停止共用串行写入与持久回执，切换后回读模型及思考强度。只看成功回包会把未生效的配置当成已应用。验收覆盖原生进程、跨登录、过期选择、未知结果和重放。

本机 Codex 的 [Goal 控制](../../implemented/feature/2026-10-14-cli-session-controls.md)走已恢复连接。创建或恢复之前先核对原生状态和默认协作模式。支持显式用户来源的原生服务自行启动目标，额外发送激活消息会产生重复回合。暂停、编辑和关闭按页面所见的目标身份核对，保留原生预算和执行归属。写请求在调用原生服务前预留持久回执，断线或无法确认时保留未知结果。验收覆盖两平台的原生模式切换、目标生命周期、旧状态、跨模式标识冲突及未接入时的拒绝。

[原生计划模式](../../implemented/feature/2026-10-14-cli-session-controls.md)在本机已接入且支持两种协作模式的会话中随发送选择。核验原生模型和强度，使用内置指令。计划和默认模式分别绑定写回执，避免同一标识跨模式复用。历史、SSH 与 WSL 不凭借该能力取得额外写权限。

Codex CLI 的手动输入建议沿用[原版单次授权](../../implemented/feature/2026-12-27-composer-suggestion-consent.md)。只有在回环管理页显式继续了本机 CLI 的登录才能请求采样。按同一连接、登录、账号配置、模型和最后完成回合签发短期标识，调用前后复查来源。原生 `thread/sample` 携带预期回合并关闭 MCP。普通发送会追加会话历史，远端历史和桌面浏览也缺少此授权。验收覆盖 Windows 原生进程、Linux CLI、原版空草稿采用、并发及回合和账号漂移。

[Preview 5 的资源与适配器](../../implemented/process/2026-12-28-upstream-preview4-rust-tauri.md)承接 Preview 4。Rust 服务按各客户端的[原生证据](../../implemented/feature/2026-11-19-native-turn-completion-time.md)传递回合完成信息。Linux 本机管理页支持 Claude Code 已产生的候选和 Harness 修订 15 的[独立输入建议](../../implemented/feature/2026-12-28-composer-suggestion-settings.md)。其余接入的采样能力仍待迁移，只读入口继续拒绝采样。

[Preview 4 合并](../../implemented/process/2026-12-28-upstream-preview4-rust-tauri.md)以发布提交 `bdb512f9` 为基线。局域网配对、设备证明与旧 Rust 登录审批由 Linux CLI 网关处理。原版桌面维护页的登录启动操作经 Tauri 本机命令执行，带资料目录的请求必须匹配当前目录。

Windows 的受管 CLI 服务支持首次选择 Bridge 接入及跨地址、模型和登录方式切换。原版确认框声明连接会断开，只有核验原进程正常退出后才提交文件事务。见[共享服务正常退出](../../implemented/feature/2026-12-28-windows-codex-account-drain.md)。

Windows 原版账号列表用[停止态接入切换](../../implemented/feature/2026-12-28-windows-codex-native-selection.md)应用 Rust 私有 API 或恢复同目录的原生配置。默认入口还可[选择旧 API 和官方登录](../../implemented/feature/2026-12-28-windows-codex-saved-selection.md)。运行中的受管 CLI 服务统一要求[当前协议的正常退出确认](../../implemented/architecture/2026-12-30-current-codex-account-runtime.md)，同路由 API 也在退出后提交。运行中的桌面应用和真实在线授权仍须单独验收。

原版 Windows 客户端页提供 [Harness 官方 Web](../../implemented/feature/2026-12-28-tauri-harness-web.md) 的本机启停和独立窗口。Linux CLI 的[手机端官方 Web 代理](../../implemented/feature/2026-12-28-rust-cli-harness-web.md)由控制台授权，插件权限独立。

Windows 原版 Claude Desktop 账号卡沿用[可选的本地 CLI 同步](../../implemented/feature/2026-10-14-local-cli-account-sync.md)。[桌面](../../implemented/feature/2026-12-25-rust-tauri-claude-native-api.md)与[本机 Claude Code](../../implemented/feature/2026-12-28-windows-claude-cli-profile-switch.md)各自核验切换结果和恢复回执。

Windows 账号页沿用[WSL 账号管理](../../implemented/feature/2026-10-25-wsl-account-management.md)的显式导入。同类桌面 API 经核验后在[已登记的目标](../../implemented/feature/2026-12-23-rust-tauri-wsl-client-profiles.md)新增接入，切换另行确认。

桌面经[独立的 Claude 控制通道](../../implemented/feature/2026-12-28-tauri-claude-remote-control.md)在 WSL 或受管 SSH 上显式继续会话或在同来源的已知项目中新建。目标主机复用[本机原生创建](../../implemented/feature/2026-12-21-rust-tauri-claude-session-create.md)的首条消息回读。只读助手和 Linux CLI 的 SSH 历史权限独立核验。

Linux CLI 网关的[本机交互终端](../../implemented/feature/2026-12-28-rust-linux-workbench-pty.md)和[命令面板](../../implemented/architecture/2026-12-24-rust-gateway-command-terminal.md)共用登录、项目与服务授权。原版工作台在发行包上通过分离、接管和确认停服验收。

Windows 原版 Claude Code 接入页使用[本机切换与中断恢复](../../implemented/feature/2026-12-28-windows-claude-cli-profile-switch.md)。宿主在保存与切换前检查本机程序及档案，登录或设置漂移时拒绝沿用原操作。桌面、WSL 与远端配置分别核验。

Linux 网关在[本机 Claude 控制](../../implemented/feature/2026-12-28-rust-linux-claude-session-control.md)已启用的回环管理入口复用原版新建聊天表单。[桌面新建](../../implemented/feature/2026-12-21-rust-tauri-claude-session-create.md)负责的原生启动、首条消息和模型核验由两个宿主共用。服务只允许从当前本机历史选择已知项目，目录键绑定当前登录、实例和目录对象。明确选择模型时只复用同登录同项目的原生目录，目录不可用时按[共享模型选择](../../implemented/feature/2026-11-04-shared-creation-model-selection.md)允许手填并核验实际设置。服务不接收浏览器指定的路径或权限。验收覆盖目录与登录变化、重复提交、未知回执、真实 CLI 写入和在同一进程内继续。

Windows 本机 CLI 的新建操作复用[已知项目目录](../../implemented/feature/2026-10-14-cli-session-creation.md)和[桌面空聊天](../../implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)。项目来自选定 Codex 目录的 CLI 索引。通过当前进程签发的项目键重查目录对象，在同一原生 owner 核验模型和创建结果。拒绝由网页直接指定本机路径、别名或启动命令。复用桌面写门禁和持久回执，保留旧 App 请求的摘要兼容性。验证覆盖两种来源的先后顺序、目录替换、空历史及重复提交。

Windows 桌面的受管 SSH 与 WSL 沿用原版命令桥。助手按目标、用户目录和 CLI 历史的目录对象签发项目选择，使用同一目标的原生服务读取新建模型。选中目录和账号配置要能跨两次短命助手调用复核。桌面只传已登记 HostId、项目键和选择意图。创建走全局写门禁及远端持久回执，账号切换盘点未完成的创建。允许桌面直接传路径会绕过已知项目边界，在 HTTP 入口复用远端写权限又会扩大只读授权。验收覆盖 Windows 到已运行的 WSL、独立助手进程、受管 SSH、旧帧、目标漂移及不可重放结果。权限依据见[受管 SSH](../../implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)、[WSL 目标](../../implemented/architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)及[终端网关只读边界](../../implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)。

Linux 本机[CLI 聊天创建](../../implemented/feature/2026-10-14-cli-session-creation.md)由回环管理入口复用原表单。目录来自 CLI 历史元数据或独立的用户登记，提交时复核目录对象。CLI 身份和 App 项目分开，沿用已运行的服务、原生来源与空聊天持久化，明确选择的模型由当前 owner 确认。验收核对原生索引里保存的类型、目录和登录边界。

新建 Codex 空聊天沿用[原版模型选择器](../../implemented/feature/2026-11-04-shared-creation-model-selection.md)和[创建回执](../../implemented/architecture/2026-12-17-rust-codex-independent-app-creation.md)。显式选择由同一个已核验的原生 owner 读取目录和执行创建，在首次写入前重读目录，在回执中核对实际模型和思考强度。仅凭短命进程回显无法证明原 App 接手后的选择。旧请求沿用原生默认值。Windows 用两份实际目录的隔离守护进程验证，Linux CLI 另验回环管理权限与未知结果隔离。

DeepSeek Harness 在 Linux CLI 接入[通用插件显式绑定和原生控制](../../implemented/feature/2026-10-28-dsh-generic-plugin-binding.md)。桌面与网关共用档案和端点核验。回环管理页显式继续后可选择模型、发送项目引用和图片、处理审批与提问、停止任务。[任务通知](../../implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)按插件档案和原生历史核验。原版界面和打包 CLI 已用插件夹具验证，第三方客户端实机兼容性仍待验收。

[Antigravity 本机历史与原生控制](../../implemented/feature/2026-11-10-antigravity-native-integration.md)在 Tauri 接入原版模型选择器，Windows 与 Linux 的账号页按来源显示登录、模型与[额度窗口](../../implemented/feature/2026-11-21-shared-quota-display.md)。Linux CLI 网关的回环管理入口在显式继续后支持原生审批、停止、模型偏好、文本及[指令发送](../../implemented/feature/2026-11-14-antigravity-native-slash-commands.md)。Linux 控制台确认安装 Hook 后，原版聊天页按会话提供排队、插话和工具审批。[ZCode 保存历史](../../implemented/feature/2026-11-03-zcode-saved-history.md)已接入本机只读路径。其余控制、完整多媒体和第三方客户端实机兼容性仍待验收。


原版账号页的配置扫描和导入沿用[桌面私有 API 档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)。显式扫描选定目录，只向主窗口提供候选摘要。其他本机来源须先核对目录边界并由原生窗口确认，禁止从已登记的其他入口串读。查模型和保存复核候选绑定的源文件、入口和档案版本，保存使用现有原子提交。把密钥交给表单再调用新增接口虽然能少维护一份候选状态，却会使页面拿到本机配置里的凭据。验收覆盖模拟上游、来源漂移、跨目录、重复导入和原版表单，旧账号切换另按 owner 与任务状态门禁处理。

桌面宿主决策经历同进程、独立 worker 与再次合并；当前 Tauri 只作本机命令宿主，由[桌面命令宿主决定](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)约束。此前同进程 HTTP Gateway 和独立 worker 决策保留为演进记录；Linux `bridge-cli` 离开交互后持续服务的锁、状态记录与 pidfd 停止边界由[桌面退出与无套接字 CLI 服务控制决定](../../implemented/architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)约束，宿主拓扑见[宿主决策](../../implemented/architecture/2026-12-16-rust-single-process-hosts.md)。WSL 的开发构建见[Linux 文件系统工作流](../../implemented/process/2026-12-16-wsl-cargo-linux-storage.md)。本篇继续跟踪完整迁移。

基于 `f1830dd3` 单独演进。Tauri 2 加载本地控制台资源，直接调用 Rust 本机用例；`bridge-desktop` 不依赖 `bridge-gateway`、Axum 或远端 Gateway transport，不启动 HTTP listener、后台 Gateway、Bridge 命名管道或 Unix socket。桌面 UI 不暴露手机、Web、配对、设备或网络服务能力；桌面退出直接结束整个 Tauri 程序。Linux 的 `bridge-cli` 以 Ratatui 提供无桌面交互；离开控制台后服务继续运行，重复启动通过固定文件锁和原子状态记录接管，只有交互中显式停止才结束 Gateway，并通过 pidfd 核验进程后发送停止信号。HTTP、订阅和 Web 工作台仅由 Linux CLI Gateway 提供；Tauri 与 CLI 可复用领域、应用和平台能力，但桌面不链接 Gateway crate，CLI 不依赖桌面运行时。领域类型不引用宿主、数据库或网络，应用按能力依赖端口，适配器互不调用。Cargo 依赖图和桌面网络服务禁用检查共同约束依赖方向。原生执行者和历史来源分离，写入前记录提交标识，未知结果不得重放。

本篇后续的 HTTP、`/api/*`、loopback、SSH/WSL 路由和 Gateway 操作描述的是 `bridge-gateway` crate 契约、合成测试或较早嵌入式 Gateway 预览事实。唯一服务宿主是 Linux `bridge-cli`，其实际交付范围以[Linux Rust 说明](../../../../docs/linux-rust.md)为准。CLI 装配 SSH helper factory，WSL 仍由 Windows 桌面按已登记的目标调用。Windows、macOS 与 Linux Tauri 桌面均不链接 Gateway。

`bridge-gateway` crate 的 Codex 本机路由契约包括带 proxy generation 的 WebSocket/JSON-RPC transport、只发现现有运行时的 Windows 优先定位器，以及只读观察。该 crate 还实现仅用户显式 `POST reconnect {activate:true}` 触发的 Windows x64 CLI/IDE 会话接管、纯文本 `turn/start`、精确 turn interrupt，以及命令、文件变更、turn-scope 权限与同步 user-input server-request 响应：写操作绑定 `CodexOwnerIdentity` 与原生 thread 状态，审批保留 JSON-RPC ID 类型、按 live thread/generation/turn 隔离、限制投影字段并在响应前原子消费，未知结果不重放。权限回包由原生 pending request 派生，接受只回送原请求 permissions，拒绝回送空对象，网页不能指定授权范围；问答严格覆盖原始问题 ID 并保留多选/自由文本答案数组。文字发送沿用 SQLite write-ahead receipts 与重复 UUID 隔离。网关不启动 daemon、不更改 provider/cwd/model；普通历史 GET 仍只读。上述 Gateway 路由只有 fake app-server/SQLite 合成测试与 Windows MSVC 编译证据，尚无真实 Codex 进程、socket、会话或消息验收，且不表示当前桌面可访问。macOS/Linux 缺少 owner proof，故写入 fail closed。已恢复 live session 的只读状态通知仅失效 crate 中的 `/api/updates` 订阅，不转发原生 payload；异步 message question、计划与 MCP server request 仍不回答。完整 timeline reducer 与断线事件续传仍未完成，详见[原生事件只读失效记录](../../implemented/architecture/2026-12-16-rust-codex-live-invalidation.md)及[原生审批与结构化问答响应记录](../../implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)。能力范围与证据细节见[被动观察记录](../../implemented/architecture/2026-12-16-rust-codex-passive-observation.md)及[显式恢复与纯文本发送记录](../../implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)。

Linux CLI Gateway 的 [Codex 历史续页](../../implemented/architecture/2026-12-17-rust-codex-rollout-history-pages.md)沿用签名游标和有界扫描。原版工作台通过 `/sync` 或旧时间线按需展开过程和正文。[原生图片与工具截图](../../implemented/bug-fix/2026-12-01-process-image-detail-preference.md)还要求本机管理权限和当前会话证据。这些 HTTP 路由由 Linux CLI 承载。

新建 thread 是独立创建用例，不伪造已有 `LiveCodexThread` 的 provenance，也不复用 `Operation::Send`。创建 UUID、项目/规范 cwd、kind、标题和可选模型意图须写入持久幂等回执；未知 `thread/start` 永不重放，已获得 thread ID 后立即落盘，只有同一次创建的后续核验可继续。Codex App 使用选择的绝对 runtime 与 `CODEX_HOME` 启动短时 `app-server --listen stdio://`，原生创建只发 `thread/start`，不发 `turn/start`；结束时关闭 stdin/等待 writer 释放，再由 App 接手。无标题沿用新 thread 专用 `thread/section/move` 物化步骤并回读完整历史，不能改名、注入假消息或用于既有 thread，依据[无名称原生聊天记录](../../implemented/bug-fix/2026-11-12-optional-codex-chat-name.md)。CLI 创建保持与 Codex App 不同的原生 daemon/source 路径；目录登记与信任继续复用[项目身份和信任确认](../../implemented/feature/2026-10-29-codex-project-trust.md)及[共享创建模型选择](../../implemented/feature/2026-11-04-shared-creation-model-selection.md)。SSH/WSL 新建最终通过版本化类型化 Rust helper，不移植 Python 源码注入。按 Windows 本机优先落地，但不降低三平台、本机/SSH/WSL 全部进入最终验收的条件。

2026-12-17 的 Gateway crate / 较早嵌入式预览曾实现本机 Codex App 空聊天与目录选择切片，相关实现记录见[本机 Codex App 新建会话与项目关联](../../implemented/architecture/2026-12-17-rust-codex-independent-app-creation.md)和[本机项目选择和信任写入](../../implemented/architecture/2026-12-17-rust-local-project-selection-and-trust.md)。旧 loopback Gateway 可浏览并登记稳定的本机目录 key，支持显式、版本化配置层信任写入；项目创建仍重读 app-server `project/list`，仅唯一匹配规范根目录和目录对象身份的原生 ID 可进入 `thread/start.projectId`。LAN 保持 `canBrowse:false`，不读取本机路径。信任和目录登记不伪造原生 App 项目；Codex 全局状态项目 ID 不直接当作 app-server ID。此 loopback/API 切片不是当前无 Gateway Tauri 或 Linux CLI 能力；远程 CLI、SSH、WSL、其他客户端及其余业务能力仍未迁移，本次切片不是完整新建兼容。

本机和远端均不依赖 Python。SSH 与 WSL 助手首次部署及升级须经用户确认，核验发布来源、目标身份和摘要，按用户和版本缓存，通过标准流通信。被动读取不安装程序、不启动发行版、不恢复线程。未通过验证的能力明确不可用。新旧版本使用隔离资料，切换前须备份、排除并发写入并验证恢复。

本机 Codex 的[编辑与分支](../../implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md#编辑原始输入)复用 Linux CLI 回环管理页的原版操作。显式接入后按原生分页历史和持久回执执行。编辑换文件后按[头文件代次](../../implemented/architecture/2026-12-17-rust-codex-rollout-history-pages.md#编辑后的历史文件)重建当前时间线。

## 当场审计

- Linux 服务操作者可在启动时显式允许[本机 Claude 控制](../../implemented/feature/2026-12-28-rust-linux-claude-session-control.md)。原版工作台根据当前登录的详情或同步页授权继续、发送、回应和停止。凭据核验、原生协议及 SQLite 回执由桌面和服务共用，两个宿主各自持有子进程。SSH、WSL 和其他登录的历史权限独立。

- [Claude CLI 本机审批与提问](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)按已核验进程接收原生待办，用一次性标识回应。桌面提交前先登记持久回执。会话历史、远端助手和 CLI 网关不从这些命令取得审批权限。

- Windows、Linux 与 Mac 桌面的 [ZCode 官方远控](2026-12-21-rust-tauri-zcode-official-remote.md)由单一任务处理心跳及只读命令。原版面板在终端被替换时按代次清空旧消息。桌面登录和 CLI 读取本机存档分别授权。

- Windows 的 SSH 与 WSL [状态观察和精确停止](../../implemented/feature/2026-12-22-rust-tauri-wsl-codex-observe-stop.md)须接通同一套已加载线程核验。未加载的助手响应省略 owner，WSL 旧判断却要求显式 false。SSH 已有写入口但观察缺少可停止的精确回合。按实际状态投影，发送及中断由目标复核 owner、回合和持久回执。只在隔离运行时和本地模拟上游验证。

- Linux CLI 的[受管 SSH](../../implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)通过同一只读助手接入原版 Claude 列表、详情和同步。先显示本机结果，再按登记主机单独取数。原版列表会预取其他客户端，因此将 SSH 读取限定在打开 Claude 列表后，避免不相关的预取触发连接。服务端重读 HostId 及别名，停用后拒绝按旧会话 ID 读取。远端记录不能作为网关本地项目的路径来源。

- [Claude 保存历史](../../implemented/feature/2026-12-19-rust-claude-readonly-history.md)在 Windows 桌面按明确选择的[受管 SSH 主机](../../implemented/feature/2026-10-14-ssh-claude-code.md)和已启用的 WSL Claude 入口迁移。助手以独立只读模式读取列表和分页文字，来源绑定本机登记、目标 Linux 用户及目录对象。普通 Codex 助手启动时会打开写入回执，WSL 账号探针能接收账号变更，两者都不适合作为历史读取入口。验证要覆盖同 UUID 跨主机、目录替换、旧游标、停用登记和拒绝写入。

- [Claude CLI 新建和首条消息](../../implemented/feature/2026-12-21-rust-tauri-claude-session-create.md)复用原生握手与持久回执。同一项目的模型目录只能参与派发前检查。Windows 和 WSL Debian 用原生 CLI 与回环模拟模型服务覆盖新建和恢复。

- 原版客户端页沿用[本机 API 档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)和[通用插件绑定](../../implemented/feature/2026-10-28-dsh-generic-plugin-binding.md)。Claude Code CLI 目录可独立于 Claude Desktop 存在。客户端清单按目录提供管理入口，原生应用安装、启停权限和运行时身份各自核验。手动绑定的 Harness 只向经核验的实例读取账号及模型，解绑前禁止写入默认原生接入。

- 启动、打包及烟测入口按[运行链审计](../../implemented/process/2026-12-19-python-runtime-residual-audit.md)选取同一宿主。[Windows 验证](../../implemented/process/2026-12-23-rust-windows-formal-validation-job.md)须确认原版页面实际渲染，再向当前主窗发出关闭请求。Linux 桌面与[控制台配对](../../implemented/feature/2026-12-25-rust-cli-device-access.md)分别使用隔离显示和隔离网络。旧发行链只作为历史迁移夹具和归档资料，当前运行、构建和发布入口不再调用 Python，正式切换受[产品身份与资料迁移](2026-12-22-rust-tauri-product-identity-profile-transition.md)约束。

- Linux CLI 的[登录设备与手机配对](../../implemented/feature/2026-12-25-rust-cli-device-access.md)通过实例核验的控制台管理，原版网页在隔离私网完成链接兑换和撤销。配对限流与密码封禁独立，授权消费和会话建立在同一事务中提交。手机实体设备和云绑定另行验收。

- Claude Desktop 原版“查看可用模型”从当前原生配置读取，与编辑器中的草稿查询分开。沿用[客户端目录身份](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)和[有界模型请求](../../implemented/feature/2026-12-19-rust-openai-api-model-catalog.md)。仅在显式点击后解析唯一的部署模式、配置库选择及原生接入，查询完成后复核同一目录和配置。复用最后保存的 Bridge 档案会把未启用的接入当成当前账号，直接复用 [CLI 模型目录](../../implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)又会混淆 Desktop 与 CLI 的执行者。原生配置不可用时保留独立表单，配置模型与上游目录标明来源。

- Claude Desktop 和 DeepSeek 的原版账户表单复用[本机 API 档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)和[独立配置目录](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)。客户端类型、入口和已核验的目录身份共同隔离修订号和凭据。草稿模型查询使用[共享模型目录](../../implemented/feature/2026-12-19-rust-openai-api-model-catalog.md)。Claude 按认证方式和地址限制空密钥复用，DeepSeek 只接受官方地址。保存档案只写 Bridge 私有目录，原生切换仍需独立的进程及任务核验。

- 原版列表从已认证的 `POST /api/activity` 读取本机索引的最近活动，只向已恢复且身份仍匹配的执行者读取当前回合。订阅复用[网关变化信号](../../implemented/architecture/2026-11-30-gateway-update-subscriptions.md)。Claude 保存历史的明确结束记录沿用[手机事件](../../implemented/architecture/2026-12-24-rust-mobile-events-runtime.md)和[通知账本](../../implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)，策略与已读游标按客户端及会话隔离。不得通过创建原生连接或将最后一条普通回复视为完成来填充状态。

- 历史同步沿用[有界历史页](../../implemented/architecture/2026-12-17-rust-codex-rollout-history-pages.md)、[工具白名单](../../implemented/feature/2026-12-19-rust-codex-tool-activity-history.md)和[Claude 保存记录](../../implemented/feature/2026-12-19-rust-claude-readonly-history.md)。Gateway 在授权后投影原版页面的 recent、older、range、process、body 和 watch。短期续扫绑定登录、来源、请求和文件版本。分块正文从已核验的来源读取，展示缓存不产生控制权限。按[失效游标约定](../../implemented/bug-fix/2026-11-24-live-chat-resume-and-clock.md)区分需重读的过程和可证明删除的范围。实时失效继续走[现有订阅](../../implemented/architecture/2026-11-30-gateway-update-subscriptions.md)。

- Linux CLI 已接通[移动收件箱和原生订阅](../../implemented/architecture/2026-12-24-rust-mobile-events-runtime.md)，复用[登录状态与来源边界](../../implemented/architecture/2026-12-19-rust-auth-access-state.md)。历史支持分页、范围、过程、详情和条件读取。跨版本离线缓存、后台等待轮次、云端中继与真机送达仍待验证。

- 桌面更新由[签名下载与缓存](../../implemented/architecture/2026-12-25-rust-tauri-signed-downloads.md)接通原版手动查询、历史选择、按渠道跳过、验签下载和缓存管理。正式升级、安装确认和历史版本回滚仍待验收。

- [桌面事件总线](../../implemented/architecture/2026-11-30-desktop-event-bus.md)和 [VNT](../../implemented/architecture/2026-12-02-vnt-cloud-transport.md)部分重叠。只替换宿主和网关实现，保留事件失效语义、直连与云的授权隔离、共享传输源码。
- [原生接入](2026-11-29-codex-unmodified-native-attachment.md)、[共享运行时](2026-11-08-codex-shared-desktop-runtime.md)仍为独立提案，不能把相同目录当作原 owner。[来源与能力](../../implemented/architecture/2026-12-09-client-provenance-and-capabilities.md)的安装证明与操作能力分离继续成立。
- [SSH 与 CLI](../../implemented/feature/2026-10-14-codex-cli-access.md)、[WSL](../../implemented/architecture/2026-10-24-codex-wsl-unified.md)保留来源、路径、账号与显式操作边界。确认后缓存仅替换源码注入，不授权替换用户 CLI。
- 旧中继、插件、平台退出、图标、账号与移动界面的独立决策不在此变更中。已拒绝的手动云配对退役与此不同；未发现应归档或否决的同目标提案。

## Rust 系统通知运行链

Hosted Desktop 的同一原生 stdio writer 替换由[Rust Hosted stdio](2026-12-30-rust-codex-hosted-stdio.md)承接。该路径仍需私有端点、原生身份、真实 App 和打包验收；路由核心或独立 daemon 的通过不能替代全链证据。

Linux CLI 的[入口与自动封禁通知](../../implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)以当前实例绑定的 TLS 入口和已提交认证状态为来源。通道关闭、解除封禁、旧实例和目标变化在投递前核验，复用 Rust 幂等账本；Windows Tauri 保持仅本机通知设置与显式测试。该运行切片不缩减本篇对 Hosted Desktop、旧发行退役、升级与真实授权的整体要求。

Windows 的[Hosted 同 stdio writer 候选](2026-12-30-rust-codex-hosted-stdio.md)已增加独立的运行时证明，分别绑定原 App、适配器和原生子进程。Tauri 按索引来源显式接入已加载的 Desktop 线程，被动状态读取复用同一选择规则；CLI/IDE 继续走原生 socket。原版默认账号、模型详情、额度与资料诊断使用 Hosted，会话模型和 Skill 目录遵从索引来源；Linux CLI 账号读取保持原生服务路径。Hosted 连接独立断开，不进入 CLI 挂起。普通启动准备、登记与条件恢复已有 Rust 入口，原版账号页已接状态及确认解除，解除后原 App 与任务继续运行；原版初始化的冷启动、现成连接复用和默认客户端开关已接入 Rust，并有当前原生 CLI 与隔离 App 专项。Windows 候选包已包含同版本组件、摘要清单和精确安装回滚树。尚无 Hosted 证明的运行中 App 正常退出接线、正式普通启动、官方 App 界面、真实登录与审批、签名及实际安装升级仍在整体迁移剩余项中，不能以命令专项取代。

## Alternatives considered


只替换 Electron 可快速复用 Python，但保留了源代码注入和跨层业务。让桌面继续托管同进程 HTTP Gateway 可保留桌面手机与 Web 服务，但仍让 Tauri 承担服务生命周期、端口和网络暴露；用户选择移除桌面 Gateway。独立桌面后台进程还会引入本机 IPC、实例接管和升级协调，与桌面进程退出即整体退出的规则相反。Linux CLI 仍需脱离交互控制台运行服务，保留这一单独入口但拒绝 Bridge 自有 socket IPC，改用文件锁、状态记录和 pidfd。每次连接传临时助手能减少远端残留，但会重复传输和验证。要求手动安装又会把每个目标的升级交给用户。

## 当前验证范围

当前 Windows workspace 回归按 103 个顶层目标汇总，1,505 项通过、41 项忽略；Debian x64 同样 103 个顶层目标，1,463 项通过、26 项忽略。两端严格 Clippy 通过，Linux CLI 与桌面包、Windows ZIP/NSIS、原版窗口退出和隔离 ZCode login/Secret Service 结果分别记录在运行链切换笔记。Harness 夹具使用 Linux Node 24，缺少该可执行文件会在启动夹具时失败。

Debian x64 发行包经根脚本进入 CLI，在隔离网络中验证控制台分离、再次接入和确认停止。Chromium 与 WebKit 的 1280 和 390 视口覆盖登录、历史、文件策略、WebSocket 与 SSE、终端重连及 CSRF 拒绝。官方 Harness Web 和插件另验鉴权、注销和权限。SSH 使用本地传输夹具，Antigravity 使用隔离 Hook 服务。详见 `.tmp/hosted-approval/` 的 `workspace-create.log`、`debian-expanded.log`、`workbench.log` 和 `linux-harness.log`。

## Acceptance criteria

Windows x64、macOS 与 Linux 的 x64/ARM64 均验证 Tauri 本机命令、Codex 接入及其平台边界；Windows 另验 WSL 的本机集成。桌面不运行 Bridge Gateway、不绑定 HTTP、不使用 Bridge 自有命名管道或 Unix socket，关闭窗口结束整个进程。手机、Web、HTTP/SSE/WebSocket 兼容性只在 Linux `bridge-cli` 服务入口验收；CLI 离开交互控制台后继续运行，只有交互中显式确认才停止服务。其余客户端、云、文件、终端、更新和安装仍分别核对原能力。对比桌面与 CLI 冷启动、空闲资源、历史首屏及消息延迟，区分模拟、编译、原生与打包证据。

## Risks

旧工作区的 SSH 恢复修复不在此基线，需另用契约用例覆盖。不能把构建通过当作已连接用户的原生执行者；在原生平台证据、资料恢复和跨版本验收齐备前不得接管现有安装。

Linux CLI 的 [SSH 交互终端](../../implemented/feature/2026-12-29-rust-ssh-workbench-terminal.md)以当前修订 16 的独立助手模式承接原版页面。终端登录授权与只读历史分离；浏览器传输重接复用已授权句柄，远端连接失败不重建 shell 或重放输入。Windows transport、Linux PTY、真实 SSH 回环和原版宽窄页面的验证分别留证。

同一助手的 [SSH 单条命令](../../implemented/feature/2026-12-29-rust-ssh-command-terminal.md)接入原版命令面板，与本机共用 Rust 执行器。命令摘要、目录、终端模式及输出游标独立绑定，未知结果不自动重放；旧版 Hosted Desktop、账号与平台操作和发行链仍按整体迁移要求逐项验收。
