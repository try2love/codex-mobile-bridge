# Agent Note: Tauri 桌面仅作本机命令宿主

Status: implemented

[桌面重新承载网关与原生会话](../../proposed/architecture/2027-01-01-rust-desktop-gateway.md)承接本轮同进程网关、跨平台 Hosted 初始化和 Windows 交付。下文保留本篇独立理由与原验收范围；当前扩展能力和现场验收缺口见该记录。

## Problem

用户明确要求桌面程序退出就是整体退出，桌面版不再运行自己的 Gateway 服务，也不使用本机命名管道或 Unix 套接字。此前“同进程桌面 Gateway”决定仍让 Tauri 绑定 HTTP listener，并把手机、网页、配对、设备和网络入口继续放在桌面进程内；这与新的入口边界相冲突。共享网页仍需要 HTTP、SSE 和 WebSocket，因此不能把它们伪装成 Tauri 命令或在桌面保留一个隐形服务。

## Decision

`bridge-desktop` 可链接 `bridge-transport`，但仅作为按需启动、经 HostId 登记解析的 SSH typed-helper 客户端；它不链接 `bridge-gateway`、Axum 或 `bridge-remote` 可执行 crate。Tauri `Console` 直接执行本机命令，并可在显式确认后部署 Linux x64 helper、只读加载受管 SSH 会话/历史/observe；它不创建 `RunningGateway`、不绑定 TCP、不启用自动服务、不生成 Gateway 日志或实例 ID。`start`、`stop`、`pairing`、设备管理、网络服务设置和 Gateway 地址打开操作仍明确失败关闭；桌面快照保持 `desktopServiceMode=cli-only`、`runtime.running=false`、`runtime.available=false` 和空地址列表。具体 SSH HostId、helper 完整性和确认边界见[Tauri SSH helper 读取架构](2026-12-21-tauri-managed-ssh-helper.md)。

Tauri 页面使用 `desktopServiceMode=cli-only` 隐藏服务专属导航、启停、端口、网络、通知、设备、手机配对、Gateway 日志与 Web 工作台入口；旧 Gateway 日志子页和过时的日志跳转也必须 fail closed。首页不再重复显示服务模式说明，见[移除桌面服务提示](../simplification/2026-12-21-rust-tauri-remove-desktop-service-notice.md)。Tauri 的窗口标题使用桌面控制台品牌，不把桌面误称为提供手机接入的 Gateway。Codex 活动身份仍通过本机 `app-server` 只读命令读取；该原生端点不是 Bridge 管理 IPC。Tauri 主窗口退出即关闭整个桌面程序。它不连接、不接管或停止独立 Linux CLI Gateway。

Windows 的 DeepSeek Harness 沿用[停止态配置](../feature/2026-12-21-rust-tauri-harness-stop-state-config.md)。在原版面板确认后，独立的 [DSH 官方 Web](../feature/2026-12-28-tauri-harness-web.md) 子进程绑定自己的回环地址，Rust 桌面只作为客户端，关闭程序时回收本次启动的进程组。进程身份未知时拒绝配置写入。macOS 和 Linux 桌面保留配置读取。

桌面显式创建专属 Tokio runtime，并在 Tauri builder 运行前注册其 handle；Tauri command 使用[生命周期协调器](../../../../rust/desktop/src/lifecycle.rs)同步登记，在退出开始时取消当前命令并拒绝新命令，关闭路径等待命令退出。桌面拦截 Tauri `ExitRequested`，预先阻止本轮立即退出，再在独立关闭线程中等待命令收敛、关闭进程内由 Bridge 启动的 Codex `app-server proxy` 与 Claude CLI runtime，并释放桌面持有的 Tokio runtime。清理只触及 Console 当前持有的 child；不得按进程名、PID 或端口搜索并终止外部进程，尤其不得结束用户原有 Codex App、daemon、CLI 或 thread owner。只有清理完成后桌面才再次请求 Tauri 退出；否则 `App::run` 会直接调用 `process::exit`，由析构函数执行异步 cleanup 已经太晚。

Linux `bridge-cli` 是唯一服务入口，仍链接 `bridge-gateway`，使用 Ratatui、文件锁、状态记录和 pidfd 在交互退出后保留服务；没有 `serve` 子命令，也没有 Bridge 自有管理 socket。共享 `web/` 与 `/api/*` 只由 Linux CLI Gateway 提供，本次不把 HTTP 契约移植进 Tauri 命令。

架构检查覆盖 Desktop 所依赖的平台实现，禁止其中新增 Bridge HTTP listener、Gateway 或管理命名管道/Unix socket；允许 `bridge-transport` 仅作出站 SSH stdio 客户端，不允许它扩成桌面服务。唯一 Unix socket 例外是 `bridge-platform` 中按 `app-server-control.sock` 与进程身份校验连接 Codex 原生 owner 的客户端实现；它不创建服务端端点，也不承担 Bridge 管理 IPC。较早 Windows Gateway helper 的 WSL 路由只作为历史契约保留，见[WSL 接入说明](../../../../docs/wsl-codex.md)。

本决定取代[桌面同进程 Gateway](2026-12-19-rust-desktop-embedded-gateway.md)中“桌面保留 HTTP”的部分，并更新[桌面退出与无套接字 CLI 服务控制](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)中的桌面语义；Linux CLI 的服务控制部分继续有效。封存的[早期桌面管理 IPC 决策](../../archived/architecture/2026-12-16-rust-gateway-control.md)和[早期独立桌面 Gateway 决策](../../archived/architecture/2026-12-18-rust-independent-desktop-gateway.md)保持原样作为历史记录，其中过时的当前态描述不再代表现行架构。[完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)中关于桌面 HTTP 的段落按本篇解释。

Windows 的[Hosted stdio 迁移候选](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)另外允许 Codex provider 专用的当前用户私有管道。它由原 App 的适配器公布，Tauri 只作为出站客户端，经管道对端内核 PID、SID、会话、进程创建代次与 App／适配器／原生子进程关系核验后连接同一 writer；它不接收通用管理命令，也不替代 Linux CLI 服务入口。关闭这条连接只释放 Bridge，不能退出 App、卸载其线程或使用 CLI 挂起结束共享任务。原版设置和官方 App 隔离副本已验证同一连接的接入与撤权。真实登录和用户安装升级单独验收。

## Alternatives considered

保留同进程 HTTP 可以继续支持手机和 Web 工作台，但仍让桌面承担服务生命周期和网络暴露，与用户要求相反，也会让桌面退出、端口占用和 CLI 服务所有权继续耦合。用 loopback HTTP 替代命名管道或 Unix 套接字仍然是 Gateway，不是移除 Gateway，因此不采用。把整个网页 API 改成 Tauri `invoke` 能保持桌面功能，但需要迁移 HTTP、SSE、WebSocket 和所有工作台路由，无法在不伪造能力的情况下作为本切片完成。仅把 `runtime.running` 改成假值而保留 listener 也会制造错误状态，明确拒绝。SSH helper 是后续独立的 HostId-scoped 出站客户端，不是恢复 Desktop Gateway。依赖 `App::run` 返回后由 runtime/drop 自动关闭 subprocess 不能满足本机实际需要；窗口关闭路径需要在确认 Tauri 退出前异步关闭受管理子进程，因此在事件循环内阻止第一次退出、由独立线程完成关闭、再显式发起进程退出。用进程名、端口或过期 PID 猜测 child 再强制终止可减少残留，但可能误伤用户的 Codex 和其他程序；清理只关闭 Bridge 实际持有的原生客户端。

## Consequences

桌面版不再提供手机、网页、局域网、隧道、配对、设备和通知服务；需要这些能力时必须在 Linux 上运行 `bridge-cli`。Windows、macOS 和 Linux 桌面退出不会留下可接管的后台 Gateway、Bridge 管理 IPC 或由该桌面启动的 Codex/Claude CLI runtime；清理显式关闭本机代理并保持用户原生 Codex owner 不变。Windows 包随附经 manifest/SHA 校验的 Linux x64 SSH helper；依赖边界检查允许 `bridge-transport` 的出站 SSH 适配器，但仍禁止 Desktop 链接 Gateway/Axum 或 remote executable crate。旧版[云网页代理说明](../../../../docs/cloud-web.md)与[穿透/反向代理说明](../../../../docs/external-tunnel.md)仍服务于迁移期 Electron/Python 客户端，不代表当前 Rust/Tauri 桌面能力。旧 Electron/Python 运行链以及未迁移的客户端管理能力仍需按消费者逐项退役，本决定不把未实现能力标为已迁移。

桌面命令的本机 Codex 身份读取不依赖 Bridge Gateway，但要求目标 Codex app-server 已存在且能完成 owner/配置校验；失败时保持只读错误，不启动 daemon、不回退 Python。资料目录末级 `rust-gateway` 是既有 Rust profile 的兼容路径名，不表示桌面启动 Gateway 进程；保留它以避免无说明的数据迁移，服务专属字段保存为不可自动启动。

## Verification

- `cargo test --offline --locked -p bridge-desktop -p bridge-cli`：Tauri 14 项、CLI 5 项和 PTY 生命周期 3 项通过；回归确认 Desktop 快照是 `cli-only`、`start/stop` 拒绝、无 `gateway.log` 和无 listener，并确认 CLI 离开控制台后服务保持、只有交互确认才停止。
- Windows x64 `cargo test --locked -p bridge-desktop`：48 项通过；新增退出策略回归确认主窗口关闭要求退出整个应用，非关闭事件和其他窗口不触发退出。
- `node --test tests/desktop.test.cjs tests/rust-account-identity-ui.test.cjs`：117 项通过；Tauri adapter 不再传递 Gateway instance，服务专属控件隐藏且旧 Electron 模式不变。
- `node scripts/check-rust-boundaries.cjs`：12 个 workspace crate 通过；`bridge-cli` 保持 Gateway 依赖，`bridge-desktop` 仅新增 `bridge-transport` 出站 SSH 客户端，静态边界仍拒绝 Desktop 链接 Gateway/Axum/remote executable、TCP listener 或 Bridge 管理 IPC，同时精确保留 Codex 原生 socket 客户端。
- Windows x64 新包原位替换后确认 Tauri 进程可启动且没有 TCP listener；Linux x64 helper 随包安装但该批尚未部署至真实 SSH 主机，真实 SSH 测试须由用户在桌面确认。事务见 `.local/windows-preview/20261221-044117-795/record.json`；前序无 Gateway 预览仍见[Windows 无 Gateway 预览验收](../process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)。该批没有包含 Linux Xvfb 或 macOS 原生窗口验收，后续补验见下。
- 新退出实现补齐 Tauri 主窗口关闭链：`ExitRequested` 首先被阻止，Tauri 命令排空后由专用线程结束已验证 Bridge owner 持有的 Codex/Claude subprocess，完整 drain Tokio，再允许 Tauri 结束进程；此路径不扫描或关闭用户原有 Codex。新增 Linux CLI/Desktop 构建入口默认经 WSL ext4 副本，并对架构产物检查 ELF 类型和机器型号；同时阻止 Tauri 显示旧网关日志子页与假日志跳转。
- Windows x64 最终安装记录 `.local/windows-preview/20261221-083510-281/record.json` 已列出并核验六个 payload 文件；最终 EXE SHA-256 为 `74c8af19891e3b082ce2f3b5cd996aed33faf19e9ce50bef1e31be10f69ee888`，ZIP SHA-256 为 `cfacd8e34071bf2cef73b91fd2bc1041b676e3ba0a4166f5a5ef155c1bb391aa`。同一安装 EXE 的 Tauri 主窗口正常关闭后 `0.15` 秒内退出，Bridge listener 为 `0`，直属 WebView2 child 随进程退出；随后重开 PID `33996` 留给用户观察，仍无 listener。此本机预览不是签名正式发布版，安装前旧安装与回滚材料保留在本机 `.local/windows-preview/`。
- 该批最终 `cargo test --locked --workspace` 为 473 项通过、3 项忽略；完整 `npm run test:desktop` 为 2534 项通过、10 项跳过。Windows 专项 `cargo test --locked -p bridge-desktop` 为 71 项通过、Tauri UI 为 120 项通过；Rust/Windows/Linux 入口边界、全仓 Rust 格式和两项 Windows packaging-node 回归通过，Desktop Clippy（`-D warnings`）无诊断。`npm run verify-notes` 当时校验 598 篇笔记通过；该批 Windows 预览不替代其他平台或正式安装发布验收。

2026-12-29 的 [Debian x64 补验](../process/2026-12-23-rust-linux-formal-validation-job.md)从当前候选归档解包，在隔离 Xvfb/D-Bus 中两轮关闭主窗口，均零码退出且无 Gateway listener 或日志。[Mac ARM64 补验](../process/2026-12-23-rust-macos-formal-build-job.md)核验 Foundation 私有资料目录、两轮可见窗口启动和原生正常退出，均零码结束，主进程无 TCP listener 或 Gateway 日志；错误目录隔离被启动前守卫拒绝。Mac 关闭按钮、快捷键和真实客户端会话仍待验收，当前夹具没有辅助功能授权；正式签名、历史安装升级和旧运行链退役另行留证。
