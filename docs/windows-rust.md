# Windows Rust/Tauri 开发预览

当前开发包使用 Tauri 桌面程序，复用已有资料目录和原版界面。ZIP 提供可恢复的预览事务；Setup 提供显式安装、升级、中断恢复和回滚。Windows 2.2.5 的异常安装登记仅在完整载荷和卸载器摘要符合已核验基线时修复。正式签名与线上更新链仍需单独验收；用户资料独立于程序备份保存。

当前 Tauri UI 复用项目原有 desktop/ 与 web/ 前端。概览的「启动网关」、工作台、网络设置、局域网配对和云账号连接由本进程管理；关闭主窗口、托盘退出和系统退出先释放网关。运行中修改端口或认证沿用原版重启确认，并重新核验资料目录与运行实例。Linux CLI 继续提供独立服务入口。实现与验收范围见[桌面网关计划](../.agents/notes/proposed/architecture/2027-01-01-rust-desktop-gateway.md)。

默认 Codex 的原版账号页和客户端开关已接入 Rust 初始化。确认后优先复用已经核验的同一 App 连接；没有可复用连接而 App 仍运行时，先展示任务核验缺口；在电脑端检查并保存工作后，可再次确认正常退出和初始化。取消会撤销本次确认；已知任务、审批、未决写入或目标变化继续拒绝。只有原 App、renderer 与内置 writer 全部退出，才由选定安装的内置 CLI 建立连接。尚未配置的本机开关会先显示原版初始化确认，不启动 Gateway。停用只撤销 Bridge 接入和普通启动登记，当前 App 与任务继续运行；重新启用只登记后续普通启动。启动结果未知时保留回执，刷新或新 UUID 都不会再次启动；确认原 App 和内置原生进程均已退出后，还需一次新的初始化确认。Windows x64 已用官方 App 独立副本和内置 CLI 验证会话创建、发送、停止、审批重接、菜单正常退出和二次冷启动。同一专项使用合成 API 身份与回环模型。真实账号及实际用户升级仍待验收。详见[Hosted stdio 迁移](../.agents/notes/proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。

通过原 App 接入的 Codex 审批只显示当前线程和回合的原生请求。命令可选操作由原生程序提供，取消和拒绝按本次选项区分。任一端回应后，另一端不能再次提交同一请求。线程关闭、回退或卸载后，重新接入不会恢复旧审批。验证范围见 [Hosted 原生审批专项](../.agents/notes/proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。

Windows 的本机桌面新建和模型选择需要原 App 已接入。原 App 和 CLI 即使共用同一个 Codex 目录，桌面线程仍由原 App 持有。新建回执与模型选择绑定当前原生进程。账号预检也从该进程读取身份与任务，预检本身只有读取权限。验证范围见[本机创建](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)和[账号预检](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-account-switch-preflight.md)。

## 前置条件

- Windows x64、Rust MSVC 工具链与 Visual Studio C++ Build Tools，以及项目要求的 Node.js 和 npm。
- 打包前需按 [Linux Rust 说明](linux-rust.md) 导出匹配版本的 Linux x64 `bridge-remote` 与 manifest 到 `.local/remote-helper/linux-x64`；CI 会下载并校验对应 helper artifact。
- 已安装 Microsoft Edge WebView2 Evergreen Runtime。请先在 Windows“已安装的应用”中确认运行时存在；本流程只检查前置条件，不安装或修改系统 WebView2。
- 使用本分支的独立工作树；不要在仍有未提交改动的主工作树中构建或打包。

## 构建与打包

原版「更新」页支持手动检查、按渠道跳过、历史版本选择、验签下载和缓存管理。手动检查和历史版本选择都可直接点击「下载所选版本」。下载签名绑定 Rust 归档和本机平台。当前候选 ZIP 的安装、恢复与回滚仍须使用下方预览事务。详见 [桌面更新](desktop-updates.md#rusttauri-桌面)。

在 Codex 账号页展开「扫描本机配置」。留空使用当前入口，填写其他本机目录后需在系统窗口确认。选择可用的 Responses API，按需获取模型，确认名称和模型后保存到当前入口的私有档案。文件变动后重新扫描。扫描支持提供商直接配置的 Bearer 和官方默认地址的 API Key。ChatGPT 登录、环境变量和由其他工具管理的配置继续使用各自的授权流程。

先结束任务并正常退出 Codex 桌面、CLI 和后台服务。刷新 Windows 账号页，选择已保存的 API 或默认入口中通过核验的旧版 API、ChatGPT 登录，确认共享接入变更。需要还原时从同一列表选择「原生接入」。若读到中断提示，核对当前配置后再确认恢复。旧档案只读，缺少有效 `last_refresh` 的官方登录只供查看。见[停止态接入切换](../.agents/notes/implemented/feature/2026-12-28-windows-codex-native-selection.md)和[旧档案选择](../.agents/notes/implemented/feature/2026-12-28-windows-codex-saved-selection.md)。

账号卡提示「上次 Codex 正常退出结果尚未确认」时，请先在电脑端核对原进程及其后台任务完整退出，再刷新列表。切换和中断恢复均受此检查保护；Bridge 保留原退出记录供核对。

默认目录只有受管 CLI 服务运行时，账号切换统一要求确认正常退出该服务，同地址与模型的 API 选择也使用相同流程。确认前结束所有任务并关闭其他客户端，切换成功后再打开 Codex。已可能派发的旧在线写入在原服务仍存活时保持未知，需正常退出服务后再使用原卡片核对。详见[当前协议账号事务](../.agents/notes/implemented/architecture/2026-12-30-current-codex-account-runtime.md)。

如果账号卡片提示将退出共享 CLI 服务，确认前请结束任务并关闭其他 Codex 客户端。首次切换到已保存的接入、更换地址、模型、登录方式或恢复「原生接入」会断开服务连接。Bridge 确认原进程正常退出后写入配置，切换成功后可重新打开 Codex。出现待核对提示时，先等服务退出，再刷新账号页并按原卡片核对。详见[共享服务正常退出](../.agents/notes/implemented/feature/2026-12-28-windows-codex-account-drain.md)。

在「客户端与接入」选择 DeepSeek Harness，展开「官方 Web」。官方 Web 通过当前就绪、认证和连接流程接入。扫描已安装的 `dsh.exe` 或 npm 的 `@deepseek-ai/dsh/lib/bin.js`，填写工作目录和独立的数据目录并保存。点击「启动 Harness」后，在系统窗口核对程序、运行时和两个目录。点击「打开 Harness」查看本机官方页面。关闭该页面后可以重新打开。确认任务已结束再停止 Harness 或退出 Bridge。外部启动的实例请在原应用中管理。见[Windows 官方 Web 生命周期](../.agents/notes/implemented/feature/2026-12-28-tauri-harness-web.md)。

在「客户端与接入」启用已安装的 Claude，打开「Claude 接入准备」。在 Claude 中开启开发者模式，按需复制连接目录并在 Claude Code 中确认信任。回到准备窗口点击「重新检查」和「初始化连接」。收到签名回执后显示连接状态。停用会关闭本机连接。会话控制的可用范围见 [Windows Claude Desktop](../.agents/notes/implemented/feature/2026-12-29-windows-claude-desktop-control.md)。

在工作树根目录用 npm 入口执行（Windows 默认桌面开发入口已经是 Rust/Tauri）：

```powershell
npm run desktop
npm run build:windows
```

也可以直接用 PowerShell 执行打包脚本：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package-rust-windows.ps1
```

`npm run build:windows:rust:installer` 生成 ZIP 和同批载荷的 NSIS 安装候选，校验解包后的载荷并输出 SHA-256。载荷包括桌面 EXE、许可证与说明、Linux x64 SSH helper 及其清单、`resources/codex/bridge-codex-hosted-windows-x64/` 中的 Rust Hosted EXE 与清单，以及 `resources/vnt/` 的 VNT 助手、摘要、许可证与对应源码。Hosted 组件须匹配当前 Cargo 版本、固定协议、Windows x64 架构和 SHA-256；安装和卸载只处理明确列出的文件。候选 Setup 要求当前用户已安装 WebView2，首次安装目标目录必须为空。已有登记时须显式选择安装事务。`desktop.yml` 的 `rust-windows` 作业以 `-Installer` 调用相同的 Rust 脚本，将安装器、ZIP、候选清单和对应摘要上传为 `bridge-desktop-windows-x64-rust-build`，供 `rust-assembly` 核对。

Windows Rust 候选构建从 `package.json` 读取 Tauri 产品版本与 `build.appId`，仅在 `cargo build` 子进程环境中临时用 `TAURI_CONFIG` 覆盖配置；构建后恢复调用者原有环境变量。`rust/desktop/build.rs` 也从 `package.json.version` 导出 `BRIDGE_PRODUCT_VERSION`，因此桌面 `update.current` 快照显示产品版本，而不是 Cargo crate 版本。Cargo workspace/crate 版本独立作为远端 helper 版本。新预览包使用 manifest v8，分别记录 `version`、`identifier` 与 `helperVersion`；安装器继续接受历史 v5、v6 与 v7 manifest（v5 中 `version` 按旧契约解释为 helper 版本），新安装事务使用 v2 的 `productVersion`/`helperVersion` 字段。v5 manifest 未记录独立产品版本，因此从 v5 安装产生的 v2 transaction 只能把旧 `version` 同时记入两个字段。历史 transaction v1 仍按 `previewVersion` 校验旧 helper 并可恢复或回滚。此候选格式不接入正式更新器或正式发布链。 Rust jobs 还会生成 `rust-update-candidate.json` 及 SHA-256 sidecar，记录产品 identifier/version、Rust archive、平台架构和 `rust-preview-transaction-v2`。该 manifest 明确 `signed:false`、`updaterReady:false`，不由桌面 updater 消费，也不替代旧 `bridge-update.json`；正式签名、来源 attestation、安装器和历史升级验收完成前，Rust ZIP 不能作为应用内更新。

Windows 本机归档命令也在暂存目录生成候选更新清单和它的摘要，与本次 ZIP 一同输出；重复打包会刷新已有清单。`-Unpacked` 只输出程序目录。生成失败或目标路径不合法时不替换原有归档，不需要再手动补跑清单生成器。

托管 Windows runner 在全新用户目录执行两轮候选包启动和关闭，检查主窗响应、进程退出码、TCP 监听、直接子进程与 Gateway 日志。详见[Windows 验证作业](../.agents/notes/implemented/process/2026-12-23-rust-windows-formal-validation-job.md)。

脚本会构建并准备 Rust/Tauri Windows 预览包，输出到 `dist/rust-windows`。若已完成相同源码的构建，仅执行打包：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package-rust-windows.ps1 -SkipBuild
```

仅使用脚本生成的完整包作为安装源。解包至独立目录后，将该目录的绝对路径传给安装脚本；不要手动将文件散拷到安装目录。

例如，先校验 ZIP 摘要并解包到工作树内：

```powershell
$zip = '.\dist\rust-windows\bridge-desktop-windows-x64.zip'
$hash = (Get-Content "$zip.sha256" -Raw).Trim().Split(' ')[0]
if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant() -ne $hash) { throw 'ZIP checksum mismatch' }
$unpacked = '.\.tmp\windows-rust-preview-package'
Expand-Archive -LiteralPath $zip -DestinationPath $unpacked
$package = (Resolve-Path $unpacked).Path
```

## 安装器升级和恢复

保存工作并退出桌面应用后，运行对应版本的 Setup，附加以下参数之一。关闭确认窗口即可取消。安装器仅接受当前用户的登记。遇到文件或登记不一致时保留现场。

- `--bridge-migrate` 适用于官方 Windows x64 `2.2.2` 和 `2.2.3` 的完整安装。先退出旧桌面并停止其网关。安装器按登记版本逐项核对发布文件和卸载器，允许保留原有的普通文件 `debug.log`。开发包、已有原位预览及带有其他额外文件的目录均会被拒绝。旧凭据留在原资料目录，网关由 Linux CLI 独立运行。
- `--bridge-upgrade` 核对当前安装和新包，将原目录连同卸载器保存在同一卷的独立备份中，再发布新版本。
- `--bridge-recover` 使用同一个 Setup 继续中断的交换。安装器依次检查原目录、暂存目录和备份，核验内容后才继续。
- `--bridge-rollback` 使用当前已装版本的 Setup 恢复上一份备份和卸载登记。备份和用户资料独立保存。

本机隔离验证可运行 `powershell.exe -NoProfile -File scripts/test-rust-windows-installer.ps1 -HistoryDirectory <历史资产目录> -HistoryVersion 2.2.3`。该目录需包含所选版本的 `bridge-update.json`、Windows x64 ZIP 和 Setup。也可指定 `2.2.2`。脚本使用随机产品标识和独立缓存，从发布文件解包旧安装树，检查同卷升级、中断恢复和回滚。正式产品登记和线上签名更新须单独验收。

## 安装预览

默认目标为 `%LOCALAPPDATA%\Programs\Codex Mobile Bridge`。窗口右上角的 X 与托盘“退出应用”都会结束 Bridge 桌面程序；桌面退出前会取消待处理的 Tauri 命令、清理 Bridge 自己启动的 Codex proxy 与 Claude CLI，并等待本机 Tokio runtime 结束，不依赖进程析构完成异步关闭。清理不会按进程名或 PID 结束用户已有的 Codex App、CLI 或会话。桌面版不运行 Gateway、不监听端口、也没有 Bridge 管理 IPC。需要手机或 Web 服务时请使用 Linux `bridge-cli`。安装前可从任一入口退出，并确认安装路径中的 Bridge 已退出；较早的预览包可能另有 Gateway worker，也须确认其已退出。不要为了替换而停止 Codex App、CLI 或真实会话。安装脚本不会结束任何进程，并会再次核验目标路径无 Bridge 进程。脚本核验包清单与文件摘要，将替换前文件备份到当前工作树 `.local\windows-preview\<ID>` 下，并保存包含备份位置及来源的回滚记录。

```powershell
$package = (Resolve-Path '.\path\to\unpacked-package').Path
powershell -ExecutionPolicy Bypass -File scripts/install-rust-windows-preview.ps1 `
  -Action Install -PackageDirectory $package
```

安装成功后记下脚本显示的绝对 `record.json` 路径。若当前系统缺少 WebView2 Runtime，请先单独安装微软官方运行时并重新检查；预览脚本不会代为安装。此替换不调用 NSIS，不签名，不更改旧版卸载注册，也不代表正式升级。

若安装或回滚期间进程意外退出，先不要再次安装或手动移动目录。安装脚本会阻止同一目标的并发/未完成事务；使用原事务记录显式恢复并按摘要核验目录：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/install-rust-windows-preview.ps1 `
  -Action Recover -Record $record
```

恢复会检查安装路径进程已退出，并依据事务记录完成安装或回滚；不匹配时失败关闭且保留现场。生产操作不要设置 `-TransactionDirectory` 或 `-TestCrashPoint`；这两个参数仅供隔离测试使用，并被限制在工作树 `.tmp/windows-preview-test-<GUID>` 的同一夹具内。

## 使用与边界

Hosted Codex 候选增加同一原 App stdio writer 的 Tauri 接入命令。Desktop 来源只能连接经双向内核核验的 Hosted 端点，CLI/IDE 仍使用原生 socket；显式接入已加载线程不会发送 `thread/resume` 或改写原生恢复回执。原版默认账号列表、模型详情及身份、额度和资料诊断也使用 Hosted；会话模型和 Skill 目录按索引来源读取，网页不能提供来源或端点。`codexSessionDetach({thread})` 仅释放 Bridge 自己的连接，不能停止或卸载 App 线程。该 provider 私有管道不承载桌面管理命令或 Gateway。

Windows 普通启动组件随桌面包交付。首次初始化会准备私有副本并登记，重新开启默认客户端时只恢复登记。原版账号页确认「解除桌面 App 接管」后撤销 Bridge 连接，只恢复本事务拥有的环境值，原 App 和任务继续运行。隔离注册表与官方 App 副本已验证一次登记、两次启动、上一代失效记录替换、解除接管和正常菜单退出。测试使用合成 API 身份及回环模型。真实用户环境传播、ChatGPT 登录、额度及原位升级仍待验收。详见[Hosted stdio 迁移提案](../.agents/notes/proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。


在「客户端与接入」打开 Antigravity 的「聊天与模型」可按 App、IDE、CLI 查看本机聊天标题。重新加载会从当前用户目录重读摘要，模型和审批设置在原客户端管理。详见[本机保存历史](../.agents/notes/implemented/feature/2026-11-10-antigravity-native-integration.md)。

“客户端与接入”里的“添加客户端”沿用原版表单。Codex、Claude 和 DSH 可以登记已有的本机独立配置目录。Codex 的“扫描配置”在用户目录和当前配置的同级目录查找候选。选择独立 Codex 后，账号、模型、额度和历史读取绑定到该入口，目录身份变化时要求重新登记。移除只取消 Bridge 的登记，用户目录与旧版资料继续保留。ZCode 和 Antigravity 在同一表单选择应用程序，程序登记与登录、连接、启停权限分别核验。详见[独立客户端配置](../.agents/notes/implemented/feature/2026-12-23-rust-independent-client-profiles.md)和[Windows 默认程序](../.agents/notes/implemented/feature/2026-12-23-rust-windows-default-applications.md)。

> **运行边界：** 当前 Windows Tauri 不链接、不启动 Gateway，不监听 HTTP，也没有 Bridge 管理 pipe/socket；桌面退出即结束整个程序。Tauri 可按受管 HostId 按需启动严格 SSH transport，读取 Linux x64 远端列表、历史页、模型目录与被动 observe；helper 首次部署/升级必须由用户明确确认。Codex 自身的 `app-server-control.sock` 仍是桌面连接既有 owner 的出站客户端端点，不是 Bridge 管理 socket。本文提及的旧 Windows Gateway HTTP route 与其 SSH/WSL composition 仍是历史契约；当前 Linux CLI 已装配并校验 SSH helper factory，尚未装配 WSL helper factory。桌面与网关的发行入口已切换到 [Rust 运行链](../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md)。

Rust/Tauri 现在复用原版通知设置界面保存并读取本机 ntfy、Bark、PushPlus 与命名 Webhook 配置。密钥只在显式本机凭据 action 返回，概览快照只返回 hasToken、hasBarkKey、hasPushplusToken 和脱敏 Webhook 行；测试按钮由 Rust 构造有界请求、关闭重定向并校验下游响应，不启动 Gateway 或监听 HTTP。移动事件收件箱、聊天监控、入口地址通知和移动后台投递仍由 Linux bridge-cli Gateway 负责，Windows Tauri 不把这些能力显示为可用。

显式恢复且 owner 已核验的本机 Codex live session 现在先经过 Rust 有界类型化 turn/item 事件归约，再唤醒授权历史快照；未知事件、错线程、server request 和超限文本不会进入网页。断线或广播落后沿用 owner 核验的 `thread/read` 恢复，当前不是持久化事件 replay；合成回归不替代真实 Windows Codex 会话验收。详见[类型化时间线事件归约](../.agents/notes/implemented/architecture/2026-12-19-rust-codex-typed-timeline-deltas.md)。

Linux `bridge-cli` 的 `GET /api/accounts` 只返回脱敏活动身份。Windows Tauri 本机 `accounts({entry:"desktop",action:"list"})` 从已核验的 `accounts/index.json` 返回旧档案的名称、类型、凭据结构状态和选择能力。`activeId` 来自当前原生身份或已核验的切换结果。旧 ChatGPT 的[只读诊断](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-account-switch-preflight.md)与停止态选择分别核验。外部接管、身份漂移和运行状态不明都会阻止切换。私有 API 另支持[档案编辑](../.agents/notes/implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)。

Linux `bridge-cli` 的 Rust Gateway 提供有界 `GET /api/sessions/{id}/git-status` 与 `git-diff` 只读读取；仓库根目录绑定会话 cwd，路径遍历、符号链接和非普通文件差异均拒绝，不开放暂存或提交。Windows/macOS/Linux Tauri 桌面则通过 `gitStatus`、`gitDiff`、`gitHistory`、`gitCommitDetail`、`gitHistoricalDiff` 和 `gitBranches` 本机命令直接读取同一会话 cwd；请求不能携带 `root`/`cwd`，也不提供 Git 写入。历史提交只接受完整对象 ID，输出、超时、路径和二进制内容均有界。验证使用临时 Git 仓库与 API 合成会话，尚不等同真实用户仓库验收，详见[Rust 本机工作区 Git 状态与差异读取](../.agents/notes/implemented/feature/2026-12-20-rust-local-git-status-and-diff.md)、[Rust 本机工作区 Git 历史读取](../.agents/notes/implemented/feature/2026-12-20-rust-local-git-history.md)与[Tauri 本机 Git 命令](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-local-git-commands.md)。

Windows Tauri 概览可在用户显式展开单个索引会话后，通过 `codexHistory` 本机命令只读查看已保存历史，并以不透明游标分页；失效游标返回最近页，失败可重试。除普通用户/助手文本外，页面可显示 `bridge-codex` 已有界解析的 reasoning、命令执行、文件变化和工具活动摘要（标题、状态、输出、退出码、文件增删计数等），不返回原始 diff、命令/工具参数、图片附件或未知字段。历史请求不连接 Codex daemon、不激活会话，不创建 Bridge Gateway 或本机 IPC；窗口退出仍结束整个桌面程序。合成 SQLite/JSONL 与 UI 回归已覆盖，安装版真实用户会话仍不在本次测试中读取。详见[Tauri 本机 Codex 历史](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-history.md)与[Tauri 本机 Codex 历史活动摘要](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-history-activity.md)。

Tauri 本机工作区命令 `workspaceList`、`workspaceInfo` 和 `workspacePreview` 读取显式会话对应的 Codex CLI/IDE cwd：列表只返回有界的相对名称/类型/大小/修改时间，文件信息不接受绝对根目录，文本预览上限 512 KiB 并拒绝符号链接、重解析点、二进制和越界路径。请求先从 Codex provenance 解析并核验 cwd，不能由页面提交 `root` 或 `cwd`；桌面不通过 Gateway、HTTP 或 Bridge 管理 socket 暴露这些文件。Rust provider、Tauri action 与两份 adapter 的合成回归已覆盖，真实用户工作区仍待 Windows 原生点击验收。详见[Tauri 本机工作区命令](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-local-workspace-commands.md)。

已恢复的本机 Codex 会话还可通过 `codexSessionSkills({thread,query,offset,limit,ids,refresh})` 读取有界 Skill 目录。请求先以 session provenance 核验本机 CLI/IDE cwd，再连接同一 Codex app-server 的 `skills/list`；最多保留 8 个 SHA-256 Skill ID，分页为 1–500，搜索条件拒绝控制字符。该命令不接受路径或 profile，不能启动 daemon/Gateway、读取 token、写 Skill 文件或回退 Python；没有现有 owner 或会话 cwd 时失败关闭。详见[Tauri 本机 Codex Skill 目录](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-skills.md)。

概览中的本机 Codex 列表由 `codexSessions` Tauri 命令按需读取 SQLite 索引，支持标题/工作目录搜索、归档过滤和每页 20 条续载；不启动 daemon 或 Gateway，也不改变 HTTP/远端 helper 的 `Search` 协议形状。合成数据库和 UI 回归覆盖分页与过期响应丢弃，真实用户会话未读取。详见[Tauri 本机 Codex 会话索引发现](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-local-session-discovery.md)。

会话行的“检查状态”按钮通过 `codexSessionStatus` 只读检查单个 thread 是否已由现有 Codex app-server 加载。它只执行 `thread/loaded/list` 与不含 turns 的目标元数据读取，不启动、恢复或写入会话；`runtimeNotRunning` 与 `notLoaded` 分开显示，`ownerVerified` 不代表可写权限，迟到响应按 thread/generation 丢弃。详见[Tauri 本机 Codex 单会话运行状态](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-status.md)。

桌面命令宿主还提供只读 `codexDiagnostics({thread?})`，复用 Rust Codex 索引诊断以显示当前 home 的来源计数、schema 和指定 thread 的 rollout 可读性。它不接受客户端路径或数据库参数，不启动 owner/Gateway；空 UUID、未知字段和非法请求失败关闭。该诊断按需调用，不在窗口启动时扫描。

桌面命令宿主还提供只读 `codexRevisions({threads})`，返回当前 Codex 索引数据库摘要和最多 100 个指定 thread 的 rollout 文件摘要，用于页面判断历史是否需要刷新。thread 列表只接受非空 UUID，不接受路径、数据库参数或未知字段；读取只打开本机 Codex 索引，不启动 owner、Gateway、HTTP listener、命名管道或 Unix socket。

桌面命令宿主提供 `codexRemoteHosts(null)` 读取最多 64 个受管 SSH HostId，并在当前 Windows package 内核验 Linux x64 helper 的版本、大小、路径和 SHA-256。用户点击后可通过 `codexRemoteSessions({hostId,query,offset})` 读取远端列表，`codexRemoteHistory({hostId,thread,before,limit})` 读取分页历史，`codexRemoteModelCatalog({hostId,thread})` 查询远端当前生效的 Codex 模型目录与 provider 来源，`codexRemoteObserve({hostId,thread})` 被动读取已加载状态。所有请求只提交 HostId，不接受 alias、cwd、数据库、命令或凭据；Rust 每次从当前受信 Codex home 重新解析唯一 alias。远端读取共享 4 槽非等待并发上限，各请求有时限，资源耗尽时立即失败而不建立无界任务队列。缺少 helper 或版本不同时，`codexRemoteInstallHelper({hostId})` 会由 Rust handler 弹出 native confirmation，确认后才通过 SSH stdin 安装/复用目标用户私有 Linux x64 版本目录，校验完成后以 typed Hello 再确认。该命令不接受 renderer 提交的 `confirmed` boolean，不启动 Gateway/HTTP listener、不创建 Bridge pipe/socket、不恢复会话；也不自动回退 Python。真实 SSH 读取与 CC Switch/Magpie 兼容仍待授权用户确认远端 helper 部署后验收，详见[Tauri SSH helper 读取架构](../.agents/notes/implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)。

受管 SSH HostId 另有 Rust typed action `codexRemoteSend({hostId,thread,request,text})` 与 `codexRemoteStop({hostId,thread,turn,request})`，只提交 HostId、thread、请求 UUID 与受限文本/turn；单槽并发、固定超时，结果未知时不会自动重试。helper 验证远端 owner 并要求 thread 已加载；审批、恢复、实时事件均未开放。为保持原版 UI 不变，目前不增加 SSH 聊天控件，故这些 Rust action 尚无可见 UI 调用方，也未连接真实 SSH 主机或发送/停止真实会话。缺少匹配 helper 时 fail closed。

桌面命令 `codexSessionCreationModels` 和 `codexSessionCreate` 在受信 Codex 主目录创建 App 空聊天。`codexCliCreation`、`codexRemoteCreation` 和 `codexWslCreation` 分别从本机、受管 SSH 与正在运行的 WSL 读取已知 CLI 项目，再查询模型并创建空聊天。请求只传项目键、模型选择、标题及 UUID，远端另需已登记的 HostId。原版桌面保留现有布局。Windows 隔离守护进程、WSL 和本机 OpenSSH 已通过命令级联调，详见[新建会话与证据范围](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)。

Tauri 本机命令现另外提供显式 `codexSessionResume({thread,activate:true})`、`codexSessionSend({thread,id,text,skills,references})` 和 `codexSessionStop({thread,id,turn})`。恢复只连接并重新核验已有 Codex owner；`activate` 缺失或为假、来源不符合 attach 规则、进程身份或连接 generation 变化都会失败关闭，不启动旧 daemon。发送和停止必须使用已经显式恢复的同一进程内 live session，分别通过持久 Journal 回执绑定 owner 与请求 UUID；结果为 `unknown` 时不自动重放，停止再次核验精确 turn。发送接受纯文本、最多 8 个 Skill 以及可选的项目内 `references`；引用只能是 Tauri 概览选择器生成的相对 `path`、匹配的 `absolutePath` 和 `scope=project`，根目录由已核验 owner 的 cwd 派生，遍历、符号链接/reparse、重复项和超过 10 项都会在回执预约前拒绝。选择器只调用 `workspaceList`/`workspaceInfo`，不提供完整路径输入、`root`、`cwd`、preview 或 download；空引用不读取文件。概览中的“继续会话”按钮只在命令可用时出现，连接后可打开项目文件选择器并显示纯文本输入框；它不会把历史/状态按钮变成隐式恢复。对已恢复会话，`codexSessionApprovals({thread})` 只返回安全投影的待审批请求，`codexSessionRespond({thread,requestId,response})` 只接受原生 `decision` 或完整 `answers` 形状；审批 pending 在回应前消费，未知结果明确失败且不会重试，异步问题形状暂不混入审批接口。窗口退出会丢弃 live 连接，重新打开必须再次显式恢复；该命令宿主仍不启动 Gateway、不绑定 HTTP，也不建立 Bridge 管理 IPC。详见[Tauri 本机 Codex live 会话控制](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-live-control.md)、[Tauri 本机 Codex 审批读取与回应](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-approvals.md)、[本机 Codex 显式继续与发送](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)、[Tauri Codex 项目引用发送契约](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-project-reference-send.md)。

桌面还提供 `codexSessionSkills({thread,query,offset,limit,ids,refresh})` 只读读取同一会话 cwd 的原生 `skills/list`。请求先核验本机 CLI/IDE provenance，再连接现有 Codex app-server；搜索、分页、刷新和最多 8 个已选 Skill ID 均有界，响应只包含服务端生成的路径哈希 ID、名称、描述、scope 和错误投影。页面不能提交工作区路径或 Skill 文件内容，命令不写 Skill、不启动 daemon/Gateway、不读取 token、不回退 Python。详见[Tauri 本机 Codex Skill 目录](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-skills.md)。

下列 Direct Codex `/api/*` 能力描述 Gateway crate 中的实现与行为契约；Windows Tauri 当前只提供本机命令及按 HostId 绑定的 SSH typed-helper 只读命令，不能通过桌面应用访问这些 HTTP 路由。Linux `bridge-cli` 的可用路由与平台能力以 [`docs/linux-rust.md`](linux-rust.md) 说明为准。

Windows Tauri 进程是本机命令宿主，不链接 Gateway，也不启动 `bridge-gatewayd.exe`、Axum listener 或 Bridge 管理 IPC（命名管道或 Unix socket）。包内 Linux x64 helper 仅由显式 HostId SSH 操作启动，不能提供服务端接口或独立后台生命周期。Codex 自身的 `app-server-control.sock` 是连接既有 Codex CLI/IDE owner 的原生客户端协议端点，不是 Bridge 管理通道，仍用于 Codex 原生接入。桌面快照声明 `desktopServiceMode=cli-only`，服务专属页面、配对、设备、网络入口、通知和手机/Web 工作台均隐藏；Codex 活动身份由 Tauri 命令直接读取。`start`、`stop` 和 Gateway 网络设置在桌面明确拒绝，`autoStart` 不会启动服务。只有 Linux `bridge-cli` 继续提供脱离交互界面的 Gateway 服务。

“客户端与接入”页还提供本机只读安装清单。无参数 `client_install_snapshot` 命令只检查 Windows 常见路径中的 Codex、Claude Desktop 和 DeepSeek Harness 可执行文件，并返回路径候选；它不访问注册表/WindowsApps、不检查进程或账号，不读取配置、凭据、会话/历史，也不启动客户端。`available` 只表示 Windows 支持该扫描，不保证覆盖 Store/MSIX 或自定义安装。非 Windows 明确返回 unavailable；该 UI 不恢复旧客户端管理页、账号/连接状态或启停控制。真实 Windows 用户目录未作为本次测试夹具，详情见[Windows Tauri 本机客户端安装清单](../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-windows-client-install-snapshot.md)。

本机 Codex 模型目录先通过 `codexPreflight` 观察已有 app-server owner：`ready` 才读取模型目录，`blocked`/`unknown` 只返回空目录和未核验状态；预检不会启动 Codex daemon、接受网页选择的 home/provider 或回退 Python。详见[Codex owner 只读预检](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-codex-owner-preflight.md)。

同一 owner gate 也覆盖 `codexQuota` 和 `codexProfileSnapshot`；未通过核验时不读取额度，profile 响应不会把连接结果升级为已核验 owner。详见[Codex 只读身份与额度 owner gate](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-codex-read-owner-gate.md)。

完整 Windows Rust 安装包可设置当前用户登录后启动 Tauri 桌面控制台，不启动 Gateway 或 HTTP 服务。以 `--login-startup` 后台启动时窗口保持隐藏，可从 Bridge 托盘菜单打开；托盘退出会结束整个桌面进程。注册项仅写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 中精确属于当前安装程序的产品值，不需要管理员权限；开发构建、残缺包和非 Windows 平台不公开此设置。Linux Gateway 服务生命周期仍只由 `bridge-cli` 的交互确认控制。

Rust 预览使用独立资料目录 `%LOCALAPPDATA%\org.codexmobilebridge.rust.preview\rust-gateway`。若该目录尚未初始化，首次启动会从 Electron 的 `bridge-location.json` 找到旧目录，并只迁移已支持的基础 Profile 字段：Codex home、端口、LAN 开关/私网地址、UI 语言、用户名、会话时长及经过算法/迭代次数核验的 PBKDF2 密码摘要。迁移会写 `legacy-migration.json`，记录源目录及原 `config.json`/`desktop.json` 的 SHA-256；原文件原地保留，不删除、不重写。旧版账号库不会复制到 Rust 资料目录；Tauri 账号页只在已核验旧目录中读取 `accounts/index.json` 的安全元数据，不读取账号子目录凭据、不信任旧 `activeId`，详见[只读展示旧账号档案元数据](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-readonly-account-archive.md)。登录会话、绑定设备、信任设备、云账户、通知、凭据库、会话历史和其他 JSON/SQLite 均不导入，仍留在旧目录；该迁移不启用 Gateway 服务。旧认证模式或算法不受支持时不会迁移密码资料，会留在初始设置流程且源数据不变。迁移前请退出旧版 Bridge，避免两个版本同时写旧资料。Windows Tauri 只保存本机配置并读取 Codex 活动身份，不签发 HTTP 登录会话、不提供配对、设备、IP 规则或传输服务。需要这些服务时使用 Linux `bridge-cli`；请继续保留旧版资料和安装备份。

Rust 主资料根以 `%LOCALAPPDATA%\org.codexmobilebridge.rust.preview\rust-gateway` 作为固定兼容 namespace，从 Windows 本机 `LOCALAPPDATA` base 加入该 namespace，不从 Tauri bundle identifier 推导。正式 bundle id 变化时，这个 Rust profile 路径保持不变，不搬移或复制 Rust profile；该目录名是兼容存储身份，不代表正式产品仍为 preview。

ZCode 官方远控链接需要与本机 MID 一致。Bridge 依次从 `discovered.zcode.dataDirectory`、`zcodePrototype.dataDirectory` 和用户主目录的 `.zcode/v2` 定位 `telemetry-state.json`。读取前后检查目录、文件身份、重解析点与大小，无法确认时拒绝保存。[ZCode 本机 MID 受信读取](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-zcode-local-mid-reader.md)

当前还提供 `zcodeOfficialSaveLink`/`zcodeOfficialReadLink`：只在 MID 核验成功后把规范 URL 原子保存到 Rust 私有目录，旧 `zcode-official.json` 只读且不改写；该配置仍不代表官方登录、Relay 连接或设备在线。详见[ZCode 官方链接持久化](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-zcode-link-persistence.md)。

在原版客户端管理面板点击登录后，独立的隐私窗口打开 ZCode 4.2.0 网页。窗口只向 Rust 提交当前版本的 `oauth:browser_session`。Rust 核验完整返回地址、设备、登录流程和资料身份，用当前 Windows 用户的 DPAPI 保存登录。登录期间需先完成或取消，再连接或更换链接。WebView2 已用合成登录验证保存、忘记及远端通用命令拒绝。[隔离 Tauri 登录窗](../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)

Windows、Mac 与 Linux 桌面在原版 ZCode 面板显式连接后，使用 `zcodeOfficialBrowse` 读取当前工作区的会话目录。展开会话时，`zcodeOfficialHistory` 仅查询已驻留的历史，按当前连接、项目、会话和服务端游标分页。空闲期间每 5 秒查询配对状态，15 秒未收到有效确认或终端被替换时清除本次连接的列表与消息。重新连接需再次点击。浏览器验证使用合成 IPC，真实账号及官方 Relay 互通待验收。详见[显式连接与只读历史](../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)。

下列接口和行为仅描述 `bridge-gateway` crate 内的 API 合同及合成测试，不是当前 Windows Tauri 命令或可访问的 HTTP 路由；Linux `bridge-cli` 已交付路由仍以 [`docs/linux-rust.md`](linux-rust.md) 为准。

真实 `.codex` 数据的普通列表、历史与 `GET /api/sessions/<thread-id>/observe` 在该 Gateway 合同中仍为只读；observe 在已有 socket 上确认 CLI/IDE 会话状态和 thread/provider/cwd，Windows x64 另核验 daemon PID/创建代次、进程映像、当前用户 SID 与 socket peer，认证响应不返回消息正文。Direct Codex 只连接已存在的新版 `app-server-control.sock`；缺少 socket 或身份不符时失败关闭，不启动 daemon、不读取旧 `app-server.pid`、不回退 standalone 包或旧 Desktop `codex-ipc`。显式点击“继续会话”会调用 `POST /api/sessions/<thread-id>/reconnect {activate:true}`，只在 Windows x64 对 CLI/IDE、已有 socket 和可验证 owner 下接管既有会话；若 thread 未加载则使用原生 `thread/resume {threadId, excludeTurns:true}`，不改变 provider、cwd、model、sandbox 或权限。之后普通文本、默认模式的 `POST /api/sessions/<thread-id>/send` 可由原生 `turn/start` 提交，带持久 UUID 回执；本机当前会话最多可带 8 个 Skill ID，Gateway 持有 live operation lock 时会通过同一已核验 owner 强刷 cwd 对应的原生 `skills/list`，只发送服务端解析出的 name/path，不接受客户端任意路径；未知结果不重放。Skill 目录接口本身仍只读，SSH HostId 的 Skill 目录请求明确拒绝，远端 Skill 写入未开放。活动任务可由 `POST /api/sessions/<thread-id>/stop {expectedTurnId}` 精确中断，服务端发送前会重新核对仍是同一活动 turn，迟到请求不会转为停止新 turn。显式恢复且空闲时，模型目录使用当前 Codex profile 的原生 `config/read` + 分页 `model/list`；选择模型会对同一 owner/cwd/provider 复核后发送一次 `thread/settings/update`，可选 effort 按目录校验。只有匹配同 thread/generation 的设置通知在 5 秒内出现才返回已确认；未知写入不重放，当前未开放 Fast tier。此设置不切账号、provider 或全局配置。显式恢复后，具有可见命令、文件变更列表或有效 permissions 对象的审批显示在现有聊天卡片；若原生命令/文件审批仅给 `itemId`，从 owner 核验的 thread read 精确读取对应命令/差异，匹配不到就保持不可批准。页面通过同线程 `POST /api/sessions/<thread-id>/respond {requestId,response:{decision}}` 回应；原 JSON-RPC ID 保留 number/string 类型，pending 在响应发送前一次性消费，允许决策受 native `availableDecisions` 限制。权限审批仅接受原生请求中投影的 permissions 并限定当前 turn；拒绝只返回空 permissions。同步 `item/tool/requestUserInput` 与 `tool/requestUserInput` 在同一 `/respond` 路径提交完整答案数组，服务端要求问题 ID 精确匹配并生成 Codex 嵌套答案响应，不接受浏览器附加 native 字段或以空数组跳过问题。Windows x64 本机 CLI/IDE 的已恢复 live thread 另将 `agentMessage.questions` 投影为异步问题卡片；答案必须精确覆盖当前未跳过问题，每题只能有一个非空字符串，idle 使用 `turn/start`，active 使用绑定当前 turn 的 `turn/steer`。已答标记取自当前 `userMessage.content`。`codexSessionQuestions` 查询当前题目，`codexSessionSkipQuestion` 只向按 home、thread、request、question 隔离的本机 Journal 写入跳过记录，`codexSessionAnswer` 提交剩余题目。Linux CLI 回环管理入口另核验登录与原生账号，未知写入需人工核对。命令与文件审批缺少有效 turn ID 或原生上下文时不可操作；权限审批必须有对象类型 permissions，若不带 turn ID 则仅在当前 thread/generation 内有效并在 turn 完成时清除。同步问答还要求有效 turn ID 及有效 question schema；计划和 MCP server request 仍不支持。原生状态通知只触发对应只读 `/api/updates` 刷新，不转发原始 payload；timeline 增量 reducer 与 event replay 仍未支持。通用 queue/steer、计划和 MCP server request 仍不支持；项目引用只在 Windows x64 已核验的本机 CLI/IDE 会话中开放，文件附件仅限同一平台及来源且会话空闲，详见[文件附件决定](../.agents/notes/implemented/feature/2026-12-19-rust-codex-local-attachments.md)和[异步问题回应决定](../.agents/notes/implemented/feature/2026-12-19-rust-codex-async-question-response.md)。新建支持桌面 App 的独立空聊天、loopback 本机目录浏览/登记、双阶段的 Codex 配置层信任以及已信任原生项目空聊天；项目创建先核验原生列表、目录对象身份和 schema，再把唯一匹配的原生 `projectId` 绑定到 `thread/start` 并回读核实。Gateway 登记 key 不冒充原生 project ID；信任也不代替 Codex App 的原生项目登记。项目路径只在 loopback 管理监听上可见；LAN 仍可创建独立聊天但不会获得本机目录列表。远程 CLI、SSH、WSL 新建与新建聊天自定义模型仍未实现；无 Python 回退。resume、send、stop、settings、approval 或创建结果未知时不重放。未登录/CSRF 错误、非本机 host、客户端伪造 owner、未显式恢复的写入均拒绝。Linux/macOS 没有 OS owner proof，保持既有会话写入 fail closed。

此前的 Gateway crate / Windows 嵌入式预览曾实现并合成验证新建与项目链路，覆盖 fake app-server、临时 SQLite、目录身份替换、分页/重复游标、配置层信任、UUID 原生项目映射、LAN 隔离及 Windows x64 MSVC 编译；其中旧的 HTTP/API HostId 路由不是当前 Tauri 能力，Linux CLI 已装配并校验 SSH helper factory，尚未装配 WSL helper factory。历史 crate 还曾实现已登记 SSH HostId 的列表、历史、续页、详情、原生模型目录、只读 Observe 和 `/api/sessions/diagnostics` 请求；诊断兼容现有 envelope，逐台匿名汇总来源/schema/目标可读性，不返回路径、正文、HostId 或 alias；Observe 只返回 loaded/provenance/status 白名单。当前 Windows Tauri 已通过受管 HostId 和按需 typed SSH helper 提供只读列表、历史页、模型目录及 Observe，确认、摘要与 UI 分页边界见[Tauri SSH helper 读取架构](../.agents/notes/implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)；Linux CLI 已装配并校验 SSH helper factory，尚未装配 WSL helper factory。历史诊断及 helper 错误不回退 Python 或本机同 UUID。当前 Tauri 的原生部署确认已接入，但 `10.17.24.100` 上尚未部署或实测当前包版本；正式发布来源 attestation 也未完成。2026-12-17 经 Windows OpenSSH、已核验 known_hosts 与授权主机 `10.17.24.100` 完成旧版 Gateway HTTP 烟测：100 条会话、10 条+5 条续页与 82 字符详情通过；v3 Linux x64 helper 曾完成直接 stdio Observe smoke，但不覆盖 v4 diagnostics。v4 的 WSL ext4 workspace 单测为 193 项通过、1 项忽略。2026-12-18 使用随 Windows 包提供的 v4 Linux x64 helper 在授权主机直接读取 Magpie 目录，返回 22 个模型且当前模型存在；此 helper smoke 不验证 Gateway HTTP HostId、Windows Tauri 登录或诊断接口。Windows CC Switch/Magpie 合成目录回归已通过；这些旧预览没有完成真实 Rust Gateway/app-server/provider 实机验收。上述记录的历史包、EXE 和 helper 摘要，以及安装事务与回滚资料以当时对应 `.local/windows-preview/<ID>/record.json` 为准；当前无 Gateway Windows 安装及无 Gateway 实际退出证据见[Windows 无 Gateway 预览原位验收](../.agents/notes/implemented/process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)。详细边界见[本机 App 创建记录](../.agents/notes/implemented/architecture/2026-12-17-rust-codex-independent-app-creation.md)、[本机项目选择和信任](../.agents/notes/implemented/architecture/2026-12-17-rust-local-project-selection-and-trust.md)、[受管 SSH HostId 登记](../.agents/notes/implemented/architecture/2026-12-17-rust-managed-ssh-host-registry.md)、[Rust SSH host-scoped Gateway 路由](../.agents/notes/implemented/architecture/2026-12-17-rust-ssh-readonly-gateway.md)、[Windows 预览替换记录](../.agents/notes/implemented/process/2026-12-16-windows-rust-preview-installation.md)、[显式恢复与纯文本发送记录](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)、[原生事件只读失效记录](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-live-invalidation.md)及[命令与文件审批响应记录](../.agents/notes/implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)。

安装或回滚仅检查和替换 Bridge 预览目标中的文件。脚本不会结束进程，也不会停止/启动外部 Codex daemon、恢复会话或修改用户的 `.codex` 内容。不要为了安装预览关闭、重启或重连 Codex App/CLI。

## Claude 本机 CLI 会话

在默认 Claude Desktop 账号页切换 API 时，可勾选“同时应用到本机 CLI”。请先结束本机 Claude Code 任务并正常退出外部 CLI。桌面先应用所选档案，随后 CLI 使用该档案的第一个模型。若 CLI 核验失败，桌面保留已确认的选择，请在 Claude Code 接入页核对当前状态。详见[两次切换的核验与恢复](../.agents/notes/implemented/feature/2026-12-25-rust-tauri-claude-native-api.md)。

在原版 Claude Code 接入页选择「保存当前原生接入」，再为已保存的 API 选择「切换到此接入」并确认。切回时选择原生接入。若操作中断，刷新后选择「核对上次切换」。请先结束活动任务并退出外部 Claude Code。Windows 核验原生认证方式，向上游测试密钥仍由用户手动发起。详见[本机接入与中断恢复](../.agents/notes/implemented/feature/2026-12-28-windows-claude-cli-profile-switch.md)。

Rust `bridge-claude` provider 被动读取当前环境选定的 Claude CLI profile（`CLAUDE_CONFIG_DIR`，否则 `%USERPROFILE%\.claude`）下 `projects/*/*.jsonl` 普通文件。Windows Tauri 通过本机 `claudeSessions(null)`/`claudeHistory({id,before,limit})` 读取历史；会话 ID 为 `claude:<profile-origin>:<native UUID>`，游标绑定文件戳、会话身份和字节偏移，文件变化后拒绝旧游标。浏览器不传 profile、CLI binary 或 transcript 路径。

读取已启用的 WSL Claude 入口或受管 SSH 主机时，两个命令都传入 `target: {transport, hostId}`。`transport` 取 `wsl` 或 `ssh`。选定的助手须与随包清单匹配。Windows x64 已在隔离 WSL Debian 和回环 OpenSSH 验证列表、分页、同 UUID 跨来源隔离及撤销登记。此路径只提供保存历史。

主窗口通过 `claudeRemoteSession({target,id,command})` 显式继续远端 Claude Code。先提交 `command.action=preview`，确认来源后用 `resume` 提交返回的 `profileIdentity`、`sessionGuard` 和新的 `operationId`。恢复成功后用同一入口、完整远端会话 ID 和 `ownerGeneration` 查询 `status`、`models`、`approvals`，或执行 `send`、`respond`、`stop`、`close`。模型查询、发送、回应与停止各自携带操作 UUID。结果为 `unknown` 时先核对历史和执行状态。原版桌面保持现有布局，命令通过本机 Tauri 桥调用。

Tauri 通过 `claudeSessionCreate({operationId,cwd,text})` 新建本机 Claude Code CLI 会话，首条纯文本必填。需要选择模型时，先调用 `claudeSessionCreationModels({cwd})`，再提交 `model`、可选 `effort`、手填标记和 `modelCatalogIdentity`。Rust 核验当前 profile、认证、原生 CLI、目录对象及子进程注册记录，发送前读取 `get_settings` 确认选择已生效。首条消息使用独立 UUID，只有本机 JSONL 中出现匹配的原生 user 事件才确认创建。重复提交读取原回执，未知结果保留原操作 ID。关闭窗口时 Tauri 清理自己持有的子进程。

显式恢复已有会话后可发送纯文本、停止当前任务并读取同一进程的模型目录。Windows x64 在临时配置下用原生 Claude Code 2.1.358 和回环模拟模型服务验证创建、模型选择、重复提交、恢复与再次发送。真实上游和已安装界面内的会话交互仍待验收。详见[Tauri 按来源读取 Claude CLI 保存历史](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-readonly-history.md)和[新建会话](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-claude-session-create.md)。

主窗口收到 `approvalRequired` 后可以按会话和进程代次调用 `claudeSessionApprovals`。`claudeSessionRespond` 使用本次请求 ID 和独立操作 ID 回应。允许仅覆盖本次工具输入，提问须逐项回答，取消和中断使待办失效。接口与回执见[本机控制](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)。

已显式 Resume 且仍由当前 Tauri 进程持有的本机 Claude CLI owner 可通过 `claudeSessionModels({id,ownerGeneration,operationId})` 读取原生 `list_models` control response。该命令只接受匹配的 Bridge-owned owner generation 和 operation UUID，使用严格的 protocol `request_id`、有界队列、20 秒超时和取消/退出失败关闭；不会启动外部共享会话、调用 Python/Gateway、访问 HTTP 或建立 Bridge 管理 IPC。Rust 只返回去除 token、路由和未知字段后的模型 ID、名称、effort 能力及稳定的 session/generation/operation 回显；超时、迟到、未知或不匹配结果不重放。当前桌面只注册类型化 adapter 命令和 focused forwarding test，尚未把 Claude 模型目录并入通用模型选择器或开放模型写入；这保持了本切片只读边界。实现与审计见[Tauri 本机 Claude CLI 模型目录](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)。

## WSL 迁移状态

已登记且正在运行的 WSL 入口支持从同类桌面档案导入 API。Claude 需先在默认 Desktop 中应用目标档案并退出应用。导入后，在 WSL 账号列表单独选择切换。详见[WSL 接入管理](../.agents/notes/implemented/feature/2026-12-23-rust-tauri-wsl-client-profiles.md)。

Windows x64 已用真实 Claude Code 和回环模拟模型服务，在 WSL Debian 及回环 OpenSSH 验证[跨主机控制](../.agents/notes/implemented/feature/2026-12-28-tauri-claude-remote-control.md)。桌面命令 `claudeRemoteSession` 的 `create` 使用同一来源已预检的历史项目。返回的新会话编号和执行者代次用于后续操作。界面操作与真实异机仍待验收。

当前 Tauri 另提供 `wslTargets(null)`，只读取资料目录中已经登记且启用的 WSL 目标，返回不含绝对 `codexHome` 的 `id`、发行版、用户和标签安全投影；它不扫描、登记、启用/停用目标，不唤醒发行版，不执行 distro shell，也不访问 WSL 会话或停止任务。该命令不启动 Gateway、helper 或任何 Bridge 管理套接字。

Windows Tauri 另提供 `wslRunningDistributions(null)` 作为被动运行态探针：它只调用 `wsl.exe --list --running --quiet`，不传入发行版、用户或 shell 参数，不唤醒发行版、不执行 distro shell、不读取 Python/Gateway、不创建 Bridge 管理 IPC。成功返回 `status:"ready"`、发行版名称数组和 `passive:true`；超时、非零退出、解码/输出校验失败、超限或非 Windows 平台统一返回 `status:"unknown"`、空数组和 `passive:true`，不会把未知状态伪装成 stopped/empty。该命令不扫描 Linux 用户、不读取 `CODEX_HOME`，也不迁移 WSL 会话读写、停止或账号管理；只读观察不消除未来 helper 调用的停止竞态。Rust/desktop/UI focused tests 已覆盖命令参数、fail-closed 投影、严格 `null` payload 和 adapter IPC。

DeepSeek Harness 面板在 Windows 支持[停止态配置](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-harness-stop-state-config.md)与[本机官方 Web](../.agents/notes/implemented/feature/2026-12-28-tauri-harness-web.md)。扫描只查找程序。保存时核验可执行映像与进程状态，运行中或状态未知时拒绝保存。macOS 和 Linux 桌面在缺少该身份检查时禁用保存。

其余 WSL app 管理 UI 与 `Gateway /api/clients` 路由是较早 Gateway crate/预览实现记录，不属于当前无 Gateway Tauri 桌面；Linux CLI 已装配并校验 SSH helper factory，尚未装配 WSL helper factory。Windows Tauri 现提供已登记启用 WSL 目标的 `codexWslSessions`、`codexWslHistory`、显式 `codexWslObserve`、精确 `codexWslStop` 与后台 `codexWslSend` action；不提供 resume、审批、账号、terminal 或通用写入，也不经 Python/Gateway。发送只接受 HostId、已加载 thread、UUID request 与有界纯文本；不恢复/激活 thread，helper 重新核验 owner/runtime 和 idle 状态后才派发 `turn/start`。Stop 和 Send 使用 v7 typed helper 与持久 request receipts；未知结果不自动重放。Tauri 现有页面没有 WSL 聊天编辑器，因而 `codexWslSend` 尚未成为用户可见按钮/输入框，也未现场发送真实消息。用户需先显式读取目标、会话和运行状态；停止仍需本机确认。每次 helper 调用前被动核验精确 distribution 当前运行；该检查与 `wsl.exe --distribution ... --exec` 之间仍有竞态，不能保证发行版绝不被唤醒。WSL ARM64 不支持，旧 Python registry 未导入。详见[运行发行版探测记录](../.agents/notes/implemented/architecture/2026-12-18-rust-wsl-running-inventory-probe.md)、[目标身份登记记录](../.agents/notes/implemented/architecture/2026-12-18-rust-wsl-target-registry.md)、[WSL helper 路由记录](../.agents/notes/implemented/architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)、[WSL Codex 精确停止](../.agents/notes/implemented/feature/2026-12-19-rust-wsl-codex-stop.md)、[WSL Codex 会话与分页历史读取](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-sessions-history.md)、[当前 Tauri WSL observe/stop](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-observe-stop.md)及[当前 Tauri WSL 纯文本发送](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-send.md)。

## Codex 活动身份概览

原账号页现有“查看可用模型/刷新模型”仍使用原 accounts details=models 请求，不增加或替换前端控件。Windows Tauri 只接受当前活动身份摘要 ID，调用 owner-preflight 保护的 codexCatalog，在目录调用前后复核活动身份，再把经过类型化的模型 DTO 投影回原 accounts[].details.models。旧档案行不可查询，响应不包含 endpoint、header、API key 或原始配置。合成请求/投影测试通过；当前安装版的实际 WebView 点击仍待重新打包验收。

当前源码中的 Tauri 概览与账号页通过主窗口命令直接读取选定 `CODEX_HOME` 下已存在的 app-server socket，读取活动 profile/provider/model 和脱敏的官方 ChatGPT 身份；不刷新 token、不返回 API key/base URL/原始配置，只读身份命令与接入变更分别授权。Windows/Linux 在 `codexQuota(null)` 中额外要求可核验的原生 owner、`kind=chatgpt`、`requiresOpenaiAuth=true` 及 `workspaceRouting.backendOrigin=https://chatgpt.com`，只请求 `account/rateLimits/read` 并返回类型化的 primary/secondary 窗口（剩余比例、窗口时长、重置时间）；请求前后身份、配置和路由不一致时失败关闭，Rust 不持久化额度，UI 只在同一身份下短期复用内存快照，且不投影 credits、reset card、token、路由地址或原始 JSON。概览只在当前身份为官方 ChatGPT 时显示 5 小时/每周额度条；API、外部 provider、签出或 owner 缺失时不请求额度。`codexProfileSnapshot(null)` 是更窄的兼容诊断：只发送两次 `config/read`，返回 profile/provider/model、`source="codex-app-server"`、`modelSource="codex"|"magpie"` 和只读/未访问 token/未写配置标记；配置在两次读取间变化会失败关闭。`ownerVerified` 仅表示 transport 返回了可核验 owner 记录（macOS 无记录时为 false），不会把读取诊断变成写入授权。已显式恢复的本机会话另可通过 `codexSessionModelCatalog` 读取同一 owner 的模型目录，并用 `codexSessionModel` 在 idle 状态下应用一次模型/推理强度设置，只有匹配原生通知确认才成功，未知结果不重试。本机账号列表合并原生摘要、只读旧行与当前入口的私有 API。CC Switch 与 Magpie 的真实账号、原生 owner 和额度联调仍待验收。实现边界见[Rust Codex 活动身份快照决定](../.agents/notes/implemented/feature/2026-12-19-rust-codex-account-identity-snapshot.md)、[Tauri 本机只读账户页](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-readonly-codex-account-page.md)、[Tauri 本机 Codex profile 只读诊断](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-profile-snapshot.md)、[Tauri 本机活动 Codex 额度快照](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-active-codex-quota-snapshot.md)和[Tauri 本机 Codex 会话模型设置](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-model-settings.md)。

## OpenAI-compatible API 模型目录

本节记录 Gateway crate 的 API 模型目录合同和合成覆盖；当前 Windows Tauri 不暴露上游 HTTP `/models` 路由。Tauri 新增的“读取原生模型目录”按钮只调用本机 `codexCatalog` 命令，复用已核验 app-server 的 `config/read` 与 `model/list`，覆盖当前索引最近会话所对应的原生 Codex、CC Switch 和 Magpie 目录；它不请求网页传入的 URL、凭据或路径，也不回退到另一个 provider。详见[Tauri 桌面直读 Codex 原生模型目录](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-native-model-catalog.md)。

较早的“`env_key` / `env_http_headers` 尚未支持”说明已被 crate 实现取代：Windows x64 会从已核验 Codex daemon 进程读取调用方明确请求的环境变量，并在模型目录返回前复核 owner 与环境摘要；其他平台、缺少 owner proof 或读取失败仍明确拒绝，不借用 Tauri/Gateway 环境。详见[守护进程环境认证读取](../.agents/notes/implemented/feature/2026-12-19-rust-codex-verified-daemon-environment.md)。

Gateway crate 的模型目录路由在已恢复会话时，Magpie 与显式 `model_catalog_json` 使用 Codex app-server `config/read` + `model/list`；其它自定义 provider 或 OpenAI API-key profile 可按活动 profile 配置读取 OpenAI-compatible `/models`。请求不接受网页传入 URL/凭据，拒绝重定向，限制 12 秒和 1 MiB，并在结果返回前复核 profile 与已用凭据摘要。密钥只用于本机上游请求，不进入响应；`env_key` / `env_http_headers` 依赖守护进程环境读取，缺少受支持的 owner proof 时会明确拒绝，不借用 Tauri/Gateway 环境。合成测试使用 loopback fixture；当前 Windows Tauri 仅接通上述原生目录命令，OpenAI-compatible HTTP 上游仍不是桌面能力，真实 CC Switch/Magpie owner smoke 仍待完成。细节见[Rust API 模型目录决定](../.agents/notes/implemented/feature/2026-12-19-rust-openai-api-model-catalog.md)。

## Codex 项目文件引用

较早的 Gateway crate/嵌入式预览实现 Windows x64 本机 Codex CLI/IDE 的项目内文件与目录引用和有界只读 UTF-8 文本预览。只有服务端明确暴露 `projectReferences` 时，主聊天回形针才显示“引用当前项目文件”；选择器只访问当前项目，不允许 host scope 或任意绝对路径。该 Gateway 仅读文件/目录元信息，发送前核验项目相对路径、原绝对路径、链接和重复项，并把引用写进持久 send 回执及旧 CLI 文本提示，不上传、复制或自动读取文件内容。`workspace/preview` 的历史本机管理接口最多读取 512 KiB + 1 字节；移除 UTF-8 BOM 后返回文本，超限、非法 UTF-8、含 NUL 和二进制文件不返回正文。它不开放 host scope，也不声称支持图片/PDF或下载；前端隐藏此 Rust 响应未声明的下载能力。上述 route 不是当前 Windows Tauri 或 Linux CLI 的可用接口。事务 `.local/windows-preview/20261219-075506-496/record.json` 的确曾重新打开桌面并启动旧 Gateway，根路由返回 HTTP 200；当前 Codex owner 未通过核验，没有真实项目引用 `turn/start` 证据。该安装事实只记录旧包，不能外推至当前无 Gateway 预览。详见[Rust Codex 项目引用决定](../.agents/notes/implemented/feature/2026-12-18-rust-codex-project-file-references.md)。

## Codex 文件附件

旧 Gateway crate 中仅为 Windows x64、显式恢复且 owner 已核验的本机 Codex CLI/IDE 空闲会话声明 `attachments` capability；当前 Windows Tauri 没有该 Gateway upload route，Linux CLI 也未交付附件能力。旧契约中 Codex App、SSH、WSL、Linux、macOS 与其他客户端不因此获得上传能力。每个附件限制为 20 MiB，每条消息最多 10 个附件、合计最多 100 MiB；上传保存在 Gateway 私有 Rust profile 中，服务端按会话与附件 ID 派生路径，发送前重开文件句柄并校验大小及 SHA-256。图片通过原生 `localImage` 输入发送，图片路径不进入提示词；非图片文件使用经核验的本机路径提示。历史图片经会话范围内的私有预览 ID 返回，不泄露存储路径。

合成测试通过不等于曾安装的 Windows Gateway 预览接受真实上传；旧实现没有真实会话附件发送证据，且当前无 Gateway Tauri 包不提供该接口。实现决策及验证范围见[Rust Codex 文件附件决定](../.agents/notes/implemented/feature/2026-12-19-rust-codex-local-attachments.md)。

## SSH 只读路由（Gateway crate 历史契约）

本段只记录较早 Windows 嵌入式 Gateway 预览及 `bridge-gateway` crate 历史路由，不代表当前 Tauri 桌面或 Linux CLI 提供 SSH HTTP 能力。旧 Gateway crate 实现曾可通过包内 Linux x64 v4 helper，以 Codex App 保存的 HostId 读取受管 SSH 主机的会话列表、最近历史、`timeline`/`conversation`/`changes`、历史续页、正文详情、原生模型目录、只读会话状态和脱敏会话诊断。Observe 仅返回已加载标记、thread/source/provider/cwd/status，不读取消息正文；远端 `ownerVerified` 为 false，省略不可跨 helper 调用使用的 proxy generation。`/api/sessions/diagnostics` 使用 typed v4 request，计数/schema/目标可读性只回传脱敏 DTO，不含路径、标题、正文、thread UUID、HostId 或 alias；SSH 和 store 阶段分别使用固定类别，单主机故障不会清除其他主机结果。模型目录只接受 `kind=models`，在远端使用当前 thread cwd/provider 读取 Codex 生效配置与 `model/list`，保留 CC Switch/Magpie provider 及 Unicode 路由 ID；不读取认证文件、不写配置、不回退到本机。每次请求都重新从 HostId 解析本机保存的 SSH alias；包内 helper manifest、大小和 SHA-256 必须匹配，OpenSSH 严格核验既有 host key，最多 4 个并发读取、单请求 35 秒超时。会话与项目 key 绑定 HostId，读取失败绝不回退到本机。

当前 Windows Tauri 已另行提供本机 HostId-scoped SSH 列表、历史页与 observe 命令，并随包携带经摘要核验的 Linux x64 helper；首次部署/升级需 native confirmation。下列历史段中“SSH HostId 能力不是当前 Tauri 能力”仅表示旧 Gateway HTTP routes 和当时的 Web/API 集成未迁移，不能用于否定当前 Tauri 的 SSH 只读命令。真实主机测试仍需用户在桌面确认 helper 部署。

旧 Gateway 原型要求远端 helper 已位于目标 SSH 用户的 `$HOME/.cache/codex-mobile-bridge/<version>-<sha256>/`，且版本和摘要与当时包一致；它未提供首次部署、升级确认或来源签名校验界面。版本 5 stdio helper 不兼容版本 1–4 帧；历史 Windows 包需匹配摘要 helper，旧 helper 不回退。无 helper 时远端读取失败关闭。远端 SSE 曾每 4 秒轮询只读历史并仅推送变化快照，浏览器断开或登录失效后停止；它不是 Codex 原生事件流。SSH 写操作、会话创建、发送、审批、停止、重连未接入；旧 crate 仅声明 WSL 精确 stop。2026-12-17 通过 Windows OpenSSH 与真实 Gateway HTTP 对 `10.17.24.100` 做过旧版只读链路验证：100 条列表、10+5 行分页及 82 字符详情成功；此前模型目录 smoke 使用 v2 helper、Observe smoke 使用 v3。2026-12-18 v4 helper 已在该主机直接只读读取 Magpie 模型目录（22 项，当前模型匹配），但 v4 diagnostics 和更新后的 Windows Gateway HTTP/已安装 Tauri HostId 路由仍未在真实主机验收。历史 helper 直连结果不等于当前已安装 Tauri 版本/登录配置验收，也不证明当前桌面可用任何 SSH route 或远端写操作；详见[v4 helper Magpie 目录烟测](../.agents/notes/implemented/process/2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)。

## Rust 历史摘要边界

历史分页和 `/api/sessions/<thread-id>` 完整历史现在投影原生 reasoning 的 `summary_text`、命令执行、文件变更和工具调用安全摘要，沿用 `role=activity`、`kind=reasoning|commandExecution|fileChange|mcpToolCall|dynamicToolCall` 的共享 wire shape。命令只返回受界限的 command/output/exitCode/action type；文件只返回 path 与 added/removed；原始 reasoning `content`、命令/文件 diff、metadata、工具参数和未知字段不返回。详情读取继续要求签名 cursor 与版本匹配，文件活动不提供原始 diff。附件、富同步和完整归档的其他条目仍未迁移，详见[分页摘要活动](../.agents/notes/implemented/feature/2026-12-19-rust-codex-reasoning-history-activity.md)、[完整历史摘要](../.agents/notes/implemented/feature/2026-12-19-rust-codex-full-history-reasoning.md)与[工具活动安全投影](../.agents/notes/implemented/feature/2026-12-19-rust-codex-tool-activity-history.md)。

较早 Windows Gateway 预览的 CC Switch/Magpie 端到端兼容未验收。Rust 目录 fixture 覆盖活动 CC Switch profile、Unicode 路由 ID 和 Magpie provider；当时的 Gateway 目录访问需要登录并核验 Codex owner。旧安装曾用匿名 `/api/auth` 探针得到 200，但未发 Gateway `config/read` 或 `model/list`。另一次本机 Magpie `/v1/models` 只读返回 13 项，这只证明 Magpie 服务可用，不代表 Bridge Gateway 已接通。获准 SSH 主机 `10.17.24.100` 的历史 v5 helper list 通过，但 Observe/catalog 因当时 Codex daemon 映像与所选包不一致而失败关闭；未重启 Codex。详情见[Windows Rust WSL stop 预览记录](../.agents/notes/implemented/process/2026-12-19-windows-rust-wsl-stop-preview.md)。历史 v4 helper 22 项目录结果不替代当前版本验收；这些旧 Gateway 证据均不表示当前 Tauri 提供 provider route。旧安装的账号和绑定须按各自的迁移边界处理。
## 最新 Windows Rust 预览

当前候选随包校验 Linux x64 `bridge-remote` 的清单和 SHA-256，标准输入输出只接受助手协议修订 16。原版主窗关闭后进程退出。手机与 Web 服务由 Linux `bridge-cli` 提供。

**2026-12-23 的安装记录**

事务 `.local/windows-preview/20261223-204627-518/record.json` 状态 installed，产品版本 2.2.3/helper 0.1.1；本次 ZIP SHA-256 为 `48a5a83934c4fb42732d0ca75e52476124d53b9c17535fce890ac66d1cc94e67`，安装 EXE SHA-256 为 `d7ebb3f052b343be0e31ee45517fa4e21bf6f6b0e8f6a3027f291a066657c736`，helper SHA-256 为 `a57114455b115d979ae484625013ccc037445c769d5ec92edd27208b103bb3cb`。事务的 6 个载荷文件均与安装记录摘要一致；当时 PID `37312` 的 EXE 路径与安装目录相同，主窗口响应正常，唯一直接子进程为 WebView2，没有 Python 子进程或 TCP listener。替换前向精确安装路径的旧 Bridge PID `28492` 发送正常关窗请求并等待 20 秒未退出；按用户已给的替换授权结束了该 PID，未终止 Codex 进程。当时 Computer Use 原生枚举报 `codex app-server exited before returning response 1`，本次没有取得窗口 AX 或截图，故原版界面与账号面板的安装后视觉验收仍待自动化恢复后复核。该记录只覆盖当次 Windows 预览。

CC Switch/Magpie 兼容证据分层保留：此前 Windows 曾直接只读请求本机 Magpie `/v1/models` 并返回 13 项，但该请求不是 Bridge Gateway 或 Tauri Codex owner 能力；本机没有发现活动 CC Switch 进程。授权 SSH 主机 `10.17.24.100` 的历史 v5 helper 握手与只读 List 通过，Catalog 因当时目标 Codex daemon 映像与所选包不一致而失败关闭；没有重启 Codex。历史 v4 helper 返回 22 项目录不代替当前版本验收。当前 Tauri 新增本机 `codexCatalog` 与 HostId-scoped SSH list/history/model-catalog/observe；但授权主机不存在当前包摘要 helper，因此未做部署或读取，真实 CC Switch/Magpie owner/provider 兼容仍待用户通过桌面原生确认后验收。旧 Gateway 预览测试见[Windows 无 Gateway 预览原位验收](../.agents/notes/implemented/process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)、[Windows Rust WSL stop 预览记录](../.agents/notes/implemented/process/2026-12-19-windows-rust-wsl-stop-preview.md)、[Windows Codex 目录兼容 smoke](../.agents/notes/implemented/process/2026-12-17-windows-codex-catalog-compat-smoke.md)与[v4 helper Magpie smoke](../.agents/notes/implemented/process/2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)。
2026-12-20 以当前 v5 helper 对同一主机再次做临时 `/tmp` 只读 smoke：Hello 报告 Linux x86_64，活动索引 100 条、归档索引 3 条，`model_provider=magpie`；ModelCatalog 返回 typed `unavailable`，未重试、未恢复会话，临时 helper/cache 已清理。详细边界见[v5 helper Magpie 远端烟测](../.agents/notes/implemented/process/2026-12-20-rust-helper-magpie-v5-live-smoke.md)。

2026-12-21 曾在 WSL Debian ext4 重建 v5 Linux x64 helper（SHA-256 `a6d943a210aa8c050d2d7e839ced70923013bd3486efc95be3aa9336549473d4`），在授权主机 `10.17.24.100` 以临时 `HOME` 做 typed 只读 smoke：Hello 身份匹配，List 返回 100 条且 100 条均为 `model_provider=magpie`；对 Magpie 会话请求 ModelCatalog 返回 `unavailable`，未重试。临时 helper/cache/state/脚本均已清理；主机未发现 CC Switch 进程，Magpie HTTP `/v1/models` 返回 22 项，原生 control socket 存在但未证明其 owner 可核验。Windows 本机 Magpie HTTP 返回 13 项、未发现 CC Switch 进程。两端 HTTP 目录仅证明 Magpie 自身服务可读；该次烟测没有调用 Tauri HostId 路由或真实 Codex owner，后续 Tauri 已接入只读 HostId list/history/model-catalog/observe，但其真实 CC Switch/Magpie owner/provider 兼容仍未验收。具体现场证据见[Windows 无 Gateway 预览记录](../.agents/notes/implemented/process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)。

2026-12-21 当前 Windows Tauri 预览已再次原位替换，含 DeepSeek Harness 停止态配置页。安装事务 `.local/windows-preview/20261221-094314-675/record.json` 完成，六项包内 payload 摘要匹配；ZIP SHA-256 为 `dd42910ae3b708a49d9ff00cc0b127280fc17e0a71fd4026ccba561abd2ca29d`，安装 EXE SHA-256 为 `17a2b2a5ca5c9221519a9ae24011bf6d8bbe59fd7109916ddad7f07a9b3b887e`。该版本窗口关闭后已实测进程退出、唯一直属 WebView2 child 不残留；重开后当前 PID `45260` 指向目标安装 EXE，Bridge TCP listener 为 0，留给用户观察。桌面自动化工具未枚举出 Native 窗口，因此本次只记录安装/进程/退出/端口验证，不声称完成可视化界面验收。

## WSL Codex 会话

Windows Tauri 命令宿主提供 `codexWslSessions({hostId,query?,offset?})`、`codexWslHistory({hostId,thread,before?,limit?})`、`codexWslObserve({hostId,thread})` 与 `codexWslStop({hostId,thread,turn,request})` 和后台 `codexWslSend({hostId,thread,request,text})`。页面只读取本机已登记并启用的 Rust WSL target；用户显式点击读取 target、会话和运行状态，不后台扫描或自动恢复会话。停止需确认 thread 已加载、status 为 active 且带精确 turn ID；helper 再次核验 owner/turn。这些请求只接受 HostId、thread、turn、UUID request 和受限 query/page，不接受 renderer 提交 distribution、user、Codex home、helper path、SSH alias 或命令。WSL 停止和发送使用修订 16 的助手及目标用户私有回执。结果待核对时保留原请求 ID，由用户显式查询。每次操作前被动运行 `wsl.exe --list --running --quiet` 并要求完整 distribution 字符串精确匹配；observe/stop/send 的 helper 调用使用有界并发与 30 秒超时，历史读取为 60 秒。此检查存在 check/use race：发行版可在被动检查后停止，后续 `wsl.exe --distribution ... --exec` 可能重新唤醒它，WSL CLI 没有原子检查并执行接口；不能把运行状态检查表述为绝对不唤醒保证。WSL ARM64 不支持，因为当前 helper 仅 Linux x86_64。Windows x64 用候选包内的助手在 Debian WSL 与回环 OpenSSH 上验证新建、发送、错误回合拒绝、精确停止和同号回执。原生 Codex CLI 0.180.0 使用独立资料目录与回环模型，两个目标各收到一次请求。详见[WSL Codex 会话与分页历史只读读取](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-sessions-history.md)与[当前 Tauri WSL observe/stop](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-observe-stop.md)、[当前 Tauri WSL 纯文本发送](../.agents/notes/implemented/feature/2026-12-22-rust-tauri-wsl-codex-send.md)。

## 回滚

使用安装时记录的绝对回滚记录路径。回滚同样不会结束进程；若目标路径中的预览仍在运行，先正常退出它。回滚恢复替换前的 Bridge 文件，旧版卸载注册保留。

```powershell
$record = 'C:\Users\<用户名>\...\.local\windows-preview\<ID>\record.json'
powershell -ExecutionPolicy Bypass -File scripts/install-rust-windows-preview.ps1 `
  -Action Rollback -Record $record
```

回滚通过并确认旧入口可用前，勿删除 `.local\windows-preview\<ID>` 备份及记录。回滚前关闭 Bridge 窗口或从托盘退出，脚本会拒绝仍有目标目录进程运行的情况。若回滚被中断，使用同一记录执行 `-Action Recover` 后再检查旧入口。切勿通过运行旧 NSIS 卸载器来“回滚”：它可能删除与预览共用的安装目录。
Rust Windows 候选 job 还会生成 `rust-update-candidate.json` 和 SHA-256 sidecar，记录产品 identifier/version、Rust archive、平台架构及 `rust-preview-transaction-v2`。该 manifest 明确 `signed:false`、`updaterReady:false`，不由桌面 updater 消费，也不替代旧 `bridge-update.json`；正式签名、来源 attestation、安装器和历史升级验收完成前，Rust ZIP 不能作为应用内更新。
