# Agent Note: Rust/Tauri Python 运行时残留审计

Status: implemented

## Problem

开发、网关、正式构建和 SSH 助手曾通过不同入口加载 Python。仅检查 Rust 依赖图会漏掉测试夹具、打包工作流和远端脚本中的调用。

## Decision

Windows x64 已把[Claude Desktop 文件连接和原生会话控制](../feature/2026-12-29-windows-claude-desktop-control.md)接入 Tauri。原版开关、初始化、直接和暂存回执、会话列表、历史、项目首条消息、改名、压缩、文本发送、审批、停止及可核验 API 接入的模型设置由 Rust 处理。Code 的按消息分支与可逆归档通过 Windows 签名连接器夹具。真实原应用、官方登录下的模型写入与桌面附件仍需专项验收。Linux 服务没有获得这条本机桌面权限。

Linux 网关的[公共重置动态](../feature/2026-12-29-rust-account-reset-outlook.md)沿用原版设置、账号卡片和第三方通知。预测与公告按各自来源开启，个人额度与会话控制另行核验。

Linux CLI 的本机 Claude Code 待确认提醒由[现有 Rust 通知链](../architecture/2026-12-24-rust-gateway-live-notification-runtime.md)承接。仅从原登录已显式继续或创建的执行者读取待确认请求；移动收件箱与第三方账本使用摘要，投递前重新核对请求、来源与权限。它不依赖 Python manager，也不授予 SSH、WSL 或普通历史读取新的执行权限。

Windows 的[默认程序与路径](../feature/2026-12-23-rust-windows-default-applications.md)由本机 Rust 命令承接，默认客户端不再使用独立档案的页面类型。Harness 的离线插件状态只作展示，当前会话的[原生订阅](../architecture/2026-11-30-gateway-update-subscriptions.md)只唤醒已授权读取。Linux 网关的[正文窗口](../bug-fix/2026-12-09-chat-cache-first-screen-and-complete-replies.md)复用原版缓存协议，窗口和前缀核验不调用旧 Python 同步模块。

Codex 的[已保存文件审阅](../feature/2026-12-29-rust-codex-recorded-file-review.md)由 Rust 历史读取器、共享应用接口和修订 16 的类型化助手承接。原版工作台按版本和文件序号请求分片，不调用 Python store，也不借用当前 Git 差异补齐历史文件。

Linux CLI 的 [SSH 交互终端](../feature/2026-12-29-rust-ssh-workbench-terminal.md)与 [SSH 单条命令](../feature/2026-12-29-rust-ssh-command-terminal.md)共用修订 16 的独立助手通道和登录所属句柄。PTY 的轮询、WebSocket 与原版命令面板的轮询和变化订阅分别验证。浏览器使用合成远端通道，真实 OpenSSH 回环另验命令退出码、停止、正常关闭和连接丢弃后的后台任务回收，不能合并描述为跨物理主机验收。

Rust/Tauri 生产入口的当前运行时路径为：`bridge-desktop` 是 Tauri 本机命令宿主，不链接或启动 Gateway、不绑定 HTTP，也不创建 Bridge 管理 IPC；只有 Linux `bridge-cli` 以独立服务模式持有 Gateway。Codex 身份读取由 Rust `bridge-codex` 连接既有 app-server control socket；该原生端点不属于 Bridge 管理 IPC。Rust 工作区与 Tauri adapter 不导入 Python 模块，不执行 `desktop.py`，不读取 `CMB_PYTHON`，也不加载 PyInstaller 目录。

Mac ZCode 的[资料目录凭据容器](../architecture/2026-12-29-rust-macos-zcode-profile-vault.md)与受限登录窗口、登录预检、Relay 和忘记登录已接入 Rust。ARM64 存储、桌面与合成 Relay 回归通过，原版界面保持。原生 WebView 已验证合成回执、通用桌面命令拒绝和保存/忘记，并以仅 Windows 权限及隔离失效作反例；真实账号授权、完整人工交互及真实账号 Relay 仍待验收，Linux 不开放此本机登录入口。

当前入口遵循[Rust 运行链切换](2026-12-30-rust-runtime-cutover.md)。

- **Rust 生产入口**。Windows 的 `start.cmd`、macOS 的启动脚本及 `npm run desktop` 打开 Tauri。三个平台默认打包、解包和生命周期验收走 Rust。Linux 的 `start-linux.sh --cli` 与 `build:cli:linux` 提供独立网关。服务、桌面与 SSH 助手都直接使用 Rust 客户端适配器。桌面不打包 `dist/gateway`。
- **桌面原生能力**。原版界面通过 Tauri 命令调用 Rust。Windows 与 Mac 的 ZCode [独立登录](../architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)和 [Relay 浏览](../architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)仍需官方账号实测。
- **正式打包**。三个平台作业只输出 Rust 包。Windows [隔离升级](2026-12-23-rust-windows-formal-validation-job.md)和[下载授权](../architecture/2026-12-25-rust-tauri-signed-downloads.md)单独验证，既有安装的迁移见[产品身份](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)。
- **业务运行路径**。Windows 的[停止态 Codex 接入](../feature/2026-12-28-windows-codex-native-selection.md)、[当前协议账号事务](../architecture/2026-12-30-current-codex-account-runtime.md)和[Harness 官方 Web](../feature/2026-12-28-tauri-harness-web.md)由 Rust 本机命令处理。Linux CLI 的[手机端官方 Web](../feature/2026-12-28-rust-cli-harness-web.md)已用两种浏览器验证，真机待验收。Rust 的[本机 Claude 工作台](../feature/2026-12-28-rust-linux-claude-session-control.md)与[桌面新建](../feature/2026-12-21-rust-tauri-claude-session-create.md)共用原生握手及首条消息确认。Windows Tauri 使用[独立控制模式](../feature/2026-12-28-tauri-claude-remote-control.md)在 WSL 和受管 SSH 上显式继续和新建 Claude Code 会话，支持原生改名、模型和思考强度设置，以及[原生压缩和输入用量](../feature/2026-11-01-native-context-and-background-controls.md)。原版账号页的[WSL 显式导入](../feature/2026-12-23-rust-tauri-wsl-client-profiles.md)与[本机 Claude CLI 可选同步](../feature/2026-12-25-rust-tauri-claude-native-api.md)由 Rust 处理。旧网关控制链和真实异机仍需对照验收。
- Windows 受管 Codex CLI 的首次接入、同路由与跨路由 API、登录方式切换统一由 Rust 在显式正常退出后提交。预检只读取当前配置、环境与任务，不通过缓存令牌接口授权在线写入。旧在线未知回执在原服务仍存活时保持未决；运行中的 Codex Desktop App writer 仍须单独接入和验收。见[当前协议账号事务](../architecture/2026-12-30-current-codex-account-runtime.md)、[共享服务正常退出](../feature/2026-12-28-windows-codex-account-drain.md)和[原生接入提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)。
- Windows Codex 账号选择和恢复在 Rust 平台层检查现有 `normal-quit.json`，并在事务期间持有共享初始化锁。记录中任一原代 App、适配器或 writer 存活、不可核验，或记录与文件保护不可信时阻止写入；全部原代退出后保留记录。该保护不调用 Python，不授权运行中 GUI 的账号切换。见[停止态账号事务](../feature/2026-12-28-windows-codex-native-selection.md)。
- **当前原生协议与能力缺口**。完整 Codex `0.180.0` 当前导出的 `ClientRequest` 有 197 个方法，不包含 `getAuthStatus`。Rust 的账号服务预检与建议采样已移除该请求，源码边界检查阻止直接引用重新引入。Windows 账号事务统一使用确认退出和停止态文件写入；ChatGPT 采样通过当前 `account/read` 绑定用户、工作区和默认商业后端。API 登录仍缺少可用的缓存身份等值证明，独立建议因此拒绝执行，没有旧协议或新进程读取回退。停止态恢复夹具的 `account/read` 与 `codex login status` 只检查当前文件的原生解析，不证明既有服务缓存。设计、官方源码和当前验证见[账号事务与建议归属](../architecture/2026-12-30-current-codex-account-runtime.md)。这项静态守卫与受影响路径回归不覆盖全部动态分派、旧发行入口和所有 AI 提供方的真实授权。
- **开发验证**。Rust 测试和 Node 驱动使用生产资源，静态审计覆盖工作流、源码和维护脚本。云端网页的控制连接与模拟账号仍限于验收夹具。

macOS Rust 的[原生验证入口](2026-12-23-rust-macos-formal-build-job.md)使用规范短临时根目录与显式私有回执夹具，保留 owner、链接和权限拒绝。Darwin 助手安装使用接受绝对目标的原生命令，当前助手只接受修订 16；不以旧协议或 Python 补齐本机能力。

`scripts/check-rust-boundaries.cjs` 增加源码边界守卫：Rust/Tauri 源码若重新出现 `desktop.py`、`CMB_PYTHON`、`PyInstaller` 或直接执行 `python` 的进程调用，边界检查立即失败。该守卫不扫描旧 Electron 目录，避免把尚未退役的兼容链误报为新入口依赖。

## Existing decisions reviewed

- [整体 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续规定 Rust 功能边界和全量迁移验收；当前 Tauri 桌面仅作本机命令宿主，不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。
- [退役 Python Gateway 的 Direct Codex 会话连接](../simplification/2026-12-18-python-direct-codex-gateway-retirement.md)规定 Direct Codex 不回退 Python，保存历史仅只读；本审计不扩大该退役范围。
- [移除 Python Direct Codex 旧 API 退休响应](../simplification/2026-12-18-python-direct-codex-remove-legacy-api-response.md)规定旧 Direct URL 返回通用 `404`，不转发 Rust 或重放请求。
- [剥离 Python Direct Codex 会话连接 runtime](../simplification/2026-12-18-python-direct-codex-session-runtime-separation.md)规定 Hosted/账号事务仍可使用显式注入的 Python app-server adapter；这不是 Rust/Tauri 运行时依赖。
- [移除旧本机 Codex Desktop IPC 兼容](../simplification/2026-12-17-codex-desktop-retire-legacy-local-ipc.md)继续禁止旧本机 `codex-ipc` 回退；本审计不恢复该路由。

## Rust Hosted Desktop 候选

Windows 的[正式包迁移验证](2026-12-23-rust-windows-formal-validation-job.md)使用官方 2.2.2 和 2.2.3 的发布文件验证安装树交换、中断恢复与回滚。该证据覆盖隔离登记下的磁盘运行链迁移，真实用户资料、官方 App 的登录与运行验收、线上签名和旧发行链退役仍单独跟踪。

[同 stdio writer 提案](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)已有 Rust 路由、控制客户端、Windows 内核身份校验、私有记录及 `bridge-codex-hosted` 候选。Tauri 按索引来源接入原 App 已加载的 Desktop 线程，不发送 `thread/resume`；原版默认账号、模型详情、额度与资料诊断读取也绑定 Hosted，会话模型及 Skill 目录按索引来源读取。实际 EXE、Tauri 命令与当前官方 CLI 的隔离用例验证同一 PID、home、thread、provider、cwd、只读不接入、文本发送和重复去重、精确 turn 停止、私有重接、断开不影响 App 及 EOF 回收。原版账号页已接运行状态与确认解除，普通启动准备、登记及条件恢复已有 Rust 入口；解除专项证明已有 Bridge 连接撤权后原 App writer 继续存活。Windows ZIP 与 NSIS 已携带固定版本及当前协议的 Hosted EXE、摘要清单，隔离安装升级、恢复、回滚、卸载及用户文件保留均通过。当前 App utility 仍是测试进程；原版初始化按钮和默认客户端开关已接入 Rust，冷启动及现成连接复用已通过当前 CLI 的隔离专项；未接入 App 的正常退出已接入绑定确认、已知任务和未决写入拒绝、共享持久回执及完整进程退出观察；官方 App 的实际菜单和普通启动、真实界面、ChatGPT 登录及真实额度、审批、签名和实际用户升级仍待验收。因此旧 Hosted Desktop 保持本审计的 Python 剩余项，不据候选专项提前删除旧生产入口。

## Rust 系统通知运行链

Linux CLI 的入口和自动封禁通知由[Rust Gateway 系统事件来源](../architecture/2026-12-24-rust-gateway-live-notification-runtime.md)独立生成，使用当前绑定地址和已提交认证账本，复用 Rust 投递 worker。新入口不读取 Python 的地址或安全通知状态文件，也不启动 Python manager。旧 Python 生产者仍服务旧发行入口，不能据此移除尚未迁完的旧运行链。

## Alternatives considered


立即删除 `desktop/`、`desktop.py`、`bridge/**` 和 PyInstaller 构建链可以最快得到源码层面的“无 Python”结果，但会同时删除仍未迁移的 Hosted Desktop、官方远控、Claude/DeepSeek/ZCode、账号维护及旧安装回滚能力，也无法替换其发布验收，因此不采用。仅在 `controller.cjs` 中把 Python fallback 改成错误可以阻止旧 Electron 运行，却会让现有 Electron 包半失效，且不能证明 Rust 已覆盖对应业务，故不提前执行。把 Rust 通过 HTTP 或子进程调用旧 Python Gateway 则能复用功能，但违反新客户端不依赖 Python 的边界，并重新引入跨运行时身份和写入重复风险，明确拒绝。

## Consequences

当前分支只保留 Rust 运行链。保留 Git 历史可对照原有行为，旧测试退出后须在对应真实入口复核权限和平台差异。以下历史计数只对应各次执行的代码。

## Verification

当前协议账号改动的 Windows `bridge-codex` 与 `bridge-desktop` 顶层回归共 362 项通过、19 项原有忽略；Debian `bridge-codex`、Gateway 与生命周期共 390 项通过、5 项原有忽略。Windows 完整 Codex `0.180.0` 的三个原生账号顶层用例另行通过，同路由用例补验旧在线未知回执的存活进程反例也通过，子进程汇总不重复累计。原版账号与中英文提示 Node 回归 111 项通过。Debian 首次扩大回归有 11 项因测试 Host 缺少 Node 路径失败，加入已有验证工具目录后全组复验通过；未修改产品行为消除该环境失败。上述结果不包括真实在线 ChatGPT 授权或 API 独立建议能力验收。

Claude Code 待确认通知的逐项来源批次，在 Windows 的 Claude、Gateway 与生命周期顶层目标为 258 项通过、3 项原有专项忽略；Debian 为 274 项通过、4 项原有专项忽略。Windows 桌面另有 174 项通过、16 项原有专项忽略。收件箱屏蔽内部 `sourceEvent` 后两端各补验 6 项。最终 Linux CLI 候选解包后以真实 Claude Code `2.1.358` 和隔离模型服务完成原版工作台四视口回归，来源与归档摘要见[Linux 验证](2026-12-23-rust-linux-formal-validation-job.md)。这些是受影响包、专项及解包运行结果，不是一次新的三平台 workspace 全量。Codex API 独立建议的当前身份核验、Hosted writer、旧发行链和正式签名/升级验收仍按本文余项保留。

2026-12-29 的 ARM64 Mac 修正批次通过工作区全量：1,312 项通过、0 项失败、6 项忽略，102 个顶层目标与同源码 `--list` 的 1,318 项一致，定向自测子进程不重复累计。全工作区严格 Clippy 通过。逐文件 SHA-256 核对 2,983 个构建、测试及运行资源，统一行尾后与 Windows 当前工作树一致。Windows 受影响包为 47 项通过、2 项默认忽略，Debian 为 67 项通过、1 项默认忽略；两端结果单独留证，相应严格 Clippy 均通过。原始 Mac 全量的 9 个失败目标、规范临时根目录后的两个失败目标及修正复验的测试导入编译错误都保留原日志；这些失败不改写为通过。

Mac 原版账号、导航、Tauri 壳及打包入口 Node 回归为 190 项通过、1 项 Windows 专项跳过。ARM64 `2.2.4` 候选 ZIP 完成原生组装，核验归档与助手摘要、Mach-O 架构、产品身份及空 `PATH` 的桌面版本查询；实际包内助手接受修订 16 的 Hello，并拒绝修订 15 和 17。候选载荷没有 Python/Electron，详见[Mac 构建验收](2026-12-23-rust-macos-formal-build-job.md)。元数据核验与隔离图形生命周期分别记录；关闭按钮、快捷键、真实账号、Intel、签名和正式安装升级仍待验收，不覆盖当前账号协议改动，Hosted writer、API 独立建议和旧发行链余项仍独立保留。

其后的原生图形补验分别留证：[Debian x64](2026-12-23-rust-linux-formal-validation-job.md)从当前归档解包，两轮主窗口关闭均零码退出，无 Gateway 监听或日志；[Mac ARM64](2026-12-23-rust-macos-formal-build-job.md)通过新增 Swift 夹具的严格编译、两轮可见窗口启动和一次性原生正常退出请求，均零码结束且无主进程监听或 Gateway 日志。Mac 的 Foundation 目录隔离反例被启动前守卫拒绝。Mac 关闭按钮、快捷键与真实会话仍待验收，当前测试进程的辅助功能预检未授权；上述协议、Hosted writer、签名和旧发行链余项保持各自范围。

Windows Codex 正常退出记录与共享初始化锁的原生文件保护保持。平台专项的 52 项回归和 Debian 5 项记录解析证明 writer 代次、文件保护、锁排他及损坏记录拒绝；本批未改这些平台实现。当前桌面与原生账号验证见[当前协议账号事务](../architecture/2026-12-30-current-codex-account-runtime.md)。运行中 App 的 Hosted writer 已有独立隔离接入专项，仍需真实官方 App 的现场验收，不能由受管 CLI 排空推断完成，见[Hosted stdio](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)与[原生旁路提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)。

2026-12-30 在 `7f57e2f7` 后的工作树运行 Rust `python-residual` 审计工具，统计 816 个 Python 文件和 150 个调用匹配。程序路径、正文窗口、文件审阅及 SSH 终端不增加 Python 入口。调用匹配仍含旧发行、测试、Hosted Desktop、旧版终端和平台操作，不能将扫描命中等同于 Rust 依赖，也不能据默认包独立运行推断整体旧链已退役。

修订 16 的最终代码执行 `cargo test --locked --workspace --all-targets --no-fail-fast -- --test-threads=4`：Windows 为 1,372 passed、23 ignored，Debian 为 1,370 passed、9 ignored，退出码均为 0。统计只累计无筛选的主测试进程，排除夹具输出的定向子进程结果；stderr 的下一目标标题可能早于上一目标的 stdout 汇总，不能仅按相邻标题归属计数。两端全工作区 Clippy 的 `-D warnings` 通过。

原版 SSH 终端和命令面板的 Chromium/WebKit 宽窄屏共 8 项通过、无跳过和重试通过项；终端 Node 回归 66 项通过。真实 SSH 回环通过，浏览器和回环的范围分别见上述功能决定。18 包依赖边界、Rust 格式及 708 篇笔记的目录、格式、链接与归档封印通过。导出的 Linux x64 release 助手经实际 Hello 核验为修订 16，文件 SHA-256 为 `efcdcc83afd4c06cfe7f44df80f7948e903c4c35ca63d1af652f5be39883c02b`。

Windows x64 原生 OpenSSH 9.5p2 到 Debian x64 WSL 的终端专项通过，命令入口见[SSH 交互终端验收](../feature/2026-12-29-rust-ssh-workbench-terminal.md)。系统 SSH 直接运行生产传输，核验固定主机密钥、PTY、Unicode 和 stderr、命令退出码及停止、关闭、断线后的后台进程回收；Linux 发起端使用相同断言单独通过。受影响包的 Windows transport 回归为 38 项通过、2 项忽略，Debian transport 与 remote 为 66 项通过、1 项忽略；显式 SSH 专项单独运行，不重复累计父夹具和测试子进程。两端相应包的 Clippy `-D warnings` 通过。这批改动属于验收入口及共享夹具，不授予 Tauri 终端或 Gateway 权限；工作区全量与候选包仍按各自批次留证。

修订 16 的 Windows `2.2.4` ZIP、NSIS Setup 与[候选更新清单](2026-12-23-rust-candidate-update-metadata.md)完成组装；包内六个 Rust 载荷与预期摘要一致。两次窗口启动退出烟测均验证原版控件、Gateway 动作禁用、无监听端口及退出码 0。隔离安装、登记、升级、重复升级拒绝、回滚、恢复、卸载及用户文件保留检查通过。候选为未签名包，未输入已发布的历史 Electron 安装；旧用户升级及正式签名仍由产品迁移验收负责。Linux CLI 归档在空 `PATH`、无图形会话环境下完成版本查询与包内助手握手；这不替代跨物理主机验收。

Gateway 串行回归为 193 项通过、2 项忽略，修正就绪前提后的终端用例在 Windows 4 项、Debian 5 项通过。Harness 缓存与运行中回合重开在 Chromium/WebKit 宽窄屏共 8 项通过；已提交缓存的内容首屏为 72–138 毫秒，正文续读请求为零。此前默认并发全量中出现的 Harness 409 与终端未就绪失败保留为独立结果，串行与定向通过不能改写那次全量结论。
Rust 全量按[顶层测试目标](../testing/2026-10-28-regression-and-dependency-gates.md#rust-测试计数)统计，移除独立自测子进程的重复累计，并分别处理 Cargo 的 `Running` 与 `Doc-tests` 目标。2026-12-29 较早的 Windows 全量为 1,366 项通过、2 项失败、23 项忽略；Debian 全量为 1,349 项通过、7 项忽略，之后四包补测为 440 项通过、4 项忽略。先前消息中的 1,370、1,357 和 442 包含子进程重复结果，不能作为独立用例数量。各批次仍保留自身源码与命令范围，不能合并成一次最新全量。
终端就绪夹具修正后的 Windows `cargo test --locked --workspace --all-targets --no-fail-fast -- --test-threads=4` 全量为 1,368 项通过、0 项失败、23 项忽略，进程退出码 0。101 个顶层目标的总数与同一源码下 `--list` 列出的 1,391 个用例一致。独立浏览器补测中，其余四类接入缓存 16 项通过，与前述 Harness 4 项缓存、4 项运行中回合重开分别留证；文件审阅另有 4 项宽窄屏通过。此结果不等同于重新验证所有历史并发设置、原生账号或异机；旧发行与未迁移业务仍按上述范围保留。

Preview 5 工作树的 `python-residual` 统计为 803 个 Python 文件、149 个调用匹配。调用涵盖旧版发行、测试、桌面与远端操作。默认 Rust 路径通过[输入建议设置](../feature/2026-12-28-composer-suggestion-settings.md)承接 Harness 手动采样和 Claude Code 原生候选。旧宿主承担的其余预测、Hosted Desktop 和发行路径仍需按入口对照。

[Preview 4 同步](2026-12-28-upstream-preview4-rust-tauri.md)后执行 `cargo run --locked -p bridge-tools --bin python-residual`。扫描含 791 个 Python 文件和 149 处调用匹配，覆盖 Git 跟踪文件和未忽略的新文件。匹配包括测试、旧发行工作流、桌面控制器和远端操作。18 个 Rust 包另通过依赖检查。原版页面、CLI 登录与安装验收分别记录，整体退役仍受旧版业务和升级路径约束。

原 Python/Rust 运行时残留审计的隔离测试为 122 项通过、1 项平台跳过，`cargo test -p bridge-codex runtime::tests` 7 项通过。下列桌面同进程 Gateway 的测试结果是当时架构的历史验证：`cargo test --offline -p bridge-desktop` 为 12 项通过，边界检查当时确认 desktop 直接链接 `bridge-gateway`。当前 Tauri 桌面不链接 Gateway，Linux CLI 保持 Gateway 依赖；`node scripts/check-rust-boundaries.cjs` 当前 crate 数量与依赖边界应以最新代码检查为准。旧验证均为隔离合成测试，未连接真实用户 Codex 会话、SSH/WSL 目标或旧 Electron 安装。
