# 验证入口

测试应匹配改动的功能和平台。源码测试不等于已经编译、安装或在三个系统上完成真实客户端联调。

## Windows Codex 冷启动与初始化

原版账号页和客户端开关的本机初始化由 `node --test tests/accounts-ui.test.cjs` 及浏览器 `desktop-clients-home.spec.cjs` 的 `Tauri local Codex initializes` 专项覆盖。后者在 Chromium、WebKit 各验证 1280 与 760 宽度，检查取消不写入、默认开关和初始化按钮均不依赖 Gateway。

生产启动器与当前 CLI 的原生专项使用独立测试 App、临时资料和测试进程专属的 HKCU 映射。它不替换真实用户的普通启动环境，不连接真实账号或模型服务。先把 `CMB_TEST_CODEX` 指向当前原生 Codex CLI；在一次性 PowerShell 测试进程中执行：

```powershell
cargo build --locked -p bridge-codex --bin bridge-codex-hosted
cargo build --locked -p bridge-codex --example hosted-app-native --features native-fixtures
$env:CMB_TEST_HOSTED_ADAPTER = (Resolve-Path target/debug/bridge-codex-hosted.exe).Path
$env:CMB_TEST_HOSTED_LAUNCH_APP = (Resolve-Path target/debug/examples/hosted-app-native.exe).Path
Remove-Item Env:CODEX_CLI_PATH -ErrorAction SilentlyContinue
cargo test --locked -p bridge-desktop desktop::codex_hosted::initialize::native_tests::production_cold_launch_reuses_one_writer_and_unknown_results_never_restart -- --ignored --exact --nocapture --test-threads=1
cargo test --locked -p bridge-codex --test hosted_windows native_eof_exits_the_candidate_while_app_stdin_remains_open -- --ignored --exact --nocapture --test-threads=1
```

必须单独执行该忽略专项，不能让同一测试进程并行运行其他注册表用例。它验证所选 App 自带的当前 CLI、同 writer、UUID 去重、现成连接复用、默认开关登记与解除、配置字节保留、App 存活和 EOF 回收，并故意制造未就绪启动以验证未知结果不重放及账号写入阻断。它不替代官方 App 界面、真实正常退出菜单、真实审批或正式升级验收。

`native_eof_exits_the_candidate_while_app_stdin_remains_open` 使用同一独立 App EXE 作为提前退出的原生进程夹具。原 App 的输入管道保持打开且只写入半条 JSON，分别验证原生 EOF 和错误帧之后仍回收本次子进程、撤销端点并结束候选，不等待 Tokio 的不可取消 stdin 读取。该夹具不使用用户账号或伪造旧 AI 协议。

未接入 App 的正常退出执行 `cargo test --locked -p bridge-desktop desktop::codex_hosted::initialize::quit`，平台进程树与共享回执执行 `cargo test --locked -p bridge-platform codex_application`。合成进程验证完整父子关系、资料环境与程序来源、取消、伪造和重复确认、过期、配置变化、已知忙碌、未知写入、派发前失败及未知退出阻断；提交专项通过受控派发器调用生产最终审计和持久化回执，不能替代官方 UIA 菜单验收。原版开关保留二次确认的 Chromium/WebKit 宽窄屏专项为 `Tauri running Codex initialization`。

## Rust 客户端预览

Windows Hosted Codex 的原生专项使用隔离资料目录、测试 App utility 与真实当前 Codex。先设置 `CMB_TEST_CODEX` 为当前官方 CLI 的绝对 EXE 路径，再运行：

```powershell
cargo test --locked -p bridge-codex --test hosted_windows -- candidate_executable_authenticates_one_native_writer_and_reaps_only_its_child --ignored --exact --nocapture
```

Tauri 命令专项另需 `CMB_TEST_HOSTED_ADAPTER` 指向同次构建的 `bridge-codex-hosted.exe`，`CMB_TEST_HOSTED_APP` 指向 `cargo test --locked -p bridge-codex --test hosted_windows --no-run` 输出的当前测试 EXE。该 EXE 只作原 App utility 夹具，不是正式 App。运行：

```powershell
cargo test --locked -p bridge-desktop --bin bridge-desktop -- desktop::tests::hosted_codex::tauri_commands_attach_the_app_writer_without_consuming_native_resume_receipts --ignored --exact --nocapture
```

专项从私有内容摘要目录运行生产普通启动组件，核验来源选择、被动读取、已加载线程接入、恢复回执隔离、本地断开、CLI 挂起隔离、重新接入，以及原版账号页命令的解除接管、已有连接撤权、原 App writer 继续存活、原生配置与认证文件及外部环境保留，最后检查 App EOF 回收。它不证明官方 App 界面的发送、审批、登录或安装升级。普通测试不会静默启动真实客户端或使用用户登录。

Windows 包格式 7 携带 Hosted EXE 与同版本摘要清单。`cargo test --locked -p bridge-codex hosted::windows::component` 核验固定路径、版本、协议、长度、摘要、架构、硬链接及映像 pin；`cargo test --locked -p bridge-platform windows_install::payload_tests` 核验旧六文件与新八文件安装树及用户文件拒绝。`node --test tests/rust-windows-hosted-package.test.cjs tests/rust-windows-product-metadata.test.cjs` 运行包合同回归。

先运行 `scripts/package-rust-windows.ps1` 并将 ZIP 解包到隔离目录，再设置 `CMB_TEST_HOSTED_DESKTOP` 为其中 `Codex Mobile Bridge.exe` 的绝对路径，核验实际交付组件：

```powershell
cargo test --locked -p bridge-codex --test hosted_windows packaged_hosted_component_matches_the_desktop_version_and_current_protocol -- --ignored --exact --nocapture
```

`scripts/test-rust-windows-preview-install.ps1` 验证 v7 包安装和旧 v5/v6 恢复；`scripts/test-rust-windows-installer.ps1` 以随机产品登记实际运行 NSIS 安装、升级、回滚、恢复、卸载和无关文件保留。组件核验和安装专项不登记 Codex 的 `CODEX_CLI_PATH`，不替换已有用户安装，不等于官方 App 初始化或真实账号验收。当前本机证据位于 `.tmp/hosted-package-r47/`。

同组环境变量还可运行生产启动器的解除专项，使用合成环境接口，不修改用户 `CODEX_CLI_PATH`：

```powershell
cargo test --locked -p bridge-codex --lib -- hosted::windows::ordinary::tests::native::release_closes_bridge_and_preserves_the_app_writer --ignored --exact --nocapture
```

普通启动和解除的常规事务回归为 `cargo test --locked -p bridge-codex ordinary`；平台用户锁及环境值类型、条件恢复回归为 `cargo test --locked -p bridge-platform codex_launch_environment`。独立夹具在测试内部串行，产品仍拒绝并发登记；不要用全局 `--test-threads=1` 掩盖共同回归的并发行为。

Gateway 入口与安全通知的常规回归执行 `cargo test --locked --offline -p bridge-gateway --lib system_`。在存在可用私网接口的 Windows 或 Linux 上，显式运行 `cargo test --locked --offline -p bridge-gateway --test system_notifications -- --ignored --nocapture`，验证实际绑定的 TLS 入口、当前实例健康检查、第五次密码错误的已提交封禁、登录撤销、解封、去重和正常退出。该专项在临时资料目录运行，唯一投递目的地是回环 HTTP 接收器，不发送真实第三方通知。它在常规 all-targets 中明确忽略；无私网接口属于专项前提缺失，不能算通过。设计和当前产物证据见[系统通知来源](../.agents/notes/implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)。

Windows Codex 账号事务的常规回归执行 `cargo test --locked -p bridge-desktop native::codex`，覆盖确认后的退出记录、共享初始化锁及原生文件保护。真实 app-server 用例另行运行：先 `cargo test --locked -p bridge-desktop --no-run`，将 `PATH` 指向当前 Codex CLI 完整包的 `bin`，把 `TEMP` 和 `TMP` 指向短路径临时目录，再直接执行编译输出中的测试程序，参数为 `native::codex --ignored --test-threads=1`。这组用例隔离 `CODEX_HOME` 和凭据，验证停止态事务、中断恢复、同路由及跨路由的退出后切换，以及旧在线未知回执在原服务存活时保持未决；Cargo 的后台进程限制、CLI 启动器缺少完整包或 Windows Unix socket 路径超长均需作为夹具前提处理，不计入产品通过。

Rust 全工作区测试包含原生 JavaScript 宿主、归档和 HTTPS 夹具。Linux 验证环境的 PATH 需要提供原生 Node 24、`zip`、`unzip`、Git 和 OpenSSL；这组工具只用于开发验证，不是 Rust 客户端运行时依赖。WSL 构建使用 `bash scripts/cargo-linux.sh test --locked --workspace --all-targets --no-fail-fast -- --test-threads=4`，并在调用前配置相应的原生工具 PATH。

ZCode 登录夹具先用 `cargo build --locked -p bridge-desktop --features native-fixtures --example zcode-login-native` 构建。图形会话需要能加载官网 HTTPS 页面。原生窗口用合成凭据验证授权回跳、旧记录拒绝、受限 IPC、平台存储和忘记登录。夹具只用于开发验收。[权限与验证范围](../.agents/notes/implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)

- Windows 在专用 PowerShell 进程中创建新的临时目录，将 `CMB_NATIVE_FIXTURE_HOME`、`USERPROFILE`、`HOME` 指向该目录。把 `TEMP`、`TMP`、`APPDATA`、`LOCALAPPDATA` 和 `WEBVIEW2_USER_DATA_FOLDER` 分别指向其下已创建的专用目录，再运行 `target\debug\examples\zcode-login-native.exe`。
- Linux 使用 `gnome-keyring`、`libsecret-tools`、`dbus-run-session` 和 OpenSSL。`bash scripts/test-rust-linux-zcode.sh` 在独立总线和临时密钥环内执行存储及桌面专项。已登录图形会话或 Xvfb 中另运行 `bash scripts/test-rust-linux-zcode.sh "${CARGO_TARGET_DIR:-target}/debug/examples/zcode-login-native"` 验证原生窗口。
- Mac 在已登录的桌面中使用 Xcode 命令行工具和 Node 24 执行 `bash scripts/smoke-rust-macos-zcode.sh "${CARGO_TARGET_DIR:-target}/debug/examples/zcode-login-native"`，脚本先检查 Foundation 使用的资料和缓存目录。

SSH 终端的纯协议检查执行 `cargo test --locked -p bridge-transport terminal`；Linux 助手执行 `cargo test --locked -p bridge-remote --test terminal`，Gateway 执行 `cargo test --locked -p bridge-gateway --lib remote_terminal`。共享命令执行器执行 `cargo test --locked -p bridge-providers terminals::command`。Linux x64 安装 OpenSSH server 后，可显式运行 `cargo test --locked -p bridge-remote --test terminal ssh::terminal_real_ssh_loopback_preserves_receipts_and_cleans_up -- --ignored --exact --nocapture`。该夹具只启动临时回环 sshd，使用临时客户端密钥、固定主机密钥和隔离历史，同时核验 PTY、单条命令和进程回收，不读取用户聊天。

Windows x64 的原生 SSH 发起端执行 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/smoke-rust-windows-ssh.ps1`，可用 `-Distribution` 选择已有的 Debian x64 WSL 发行版。脚本在 Linux 文件系统内构建助手并启动隔离 sshd，由 Windows 测试直接调用系统 OpenSSH；不使用 SSH 包装进程。Windows 临时密钥使用当前用户专属 ACL，主机密钥固定；共享断言覆盖 PTY、单条命令及停止、关闭和断线后的远端进程回收。此入口验收传输层，不改变 Tauri 桌面与 Linux CLI Gateway 的职责。

原版 SSH 终端的浏览器回归执行 `npx playwright test -c tests/browser/ssh-terminal.config.cjs`，覆盖 Chromium/WebKit 宽窄屏。Linux 直接运行；Windows 经 WSL 启动 Linux Gateway，默认发行版 Debian，可用 `CMB_TEST_WSL_DISTRIBUTION` 指定已有发行版。`PLAYWRIGHT_BROWSERS_PATH` 应指向与锁定 Playwright 相符的浏览器缓存。浏览器使用合成远端通道；真实 SSH 与进程回收另由上述原生回环夹具验证。见 [SSH 终端决策](../.agents/notes/implemented/feature/2026-12-29-rust-ssh-workbench-terminal.md)。

设置 `CMB_TEST_CODEX` 为本机 Codex 可执行文件的绝对路径，执行 `cargo test --locked -p bridge-codex catalog::catalog_smoke::isolated_api_catalog -- --exact --ignored`。夹具用独立资料目录启动原生 stdio app-server，向本机模拟上游核对 OpenAI 和 CC Switch 两种模型目录、认证头、隐藏模型和凭据脱敏。另核对原生 `skills/list` 与发送前强制刷新选择同一路径，删除临时技能后旧标识失效。

在有交互式窗口站与 .NET Framework 4 的 Windows x64 环境运行 `cargo test --locked -p bridge-desktop desktop::claude_quit::tests::inactive_desktop -- --exact --ignored`。夹具在独立非活动桌面上启动 WPF 测试应用和原版 Tauri 命令，检查显式确认、已显示的退出菜单、拒绝恢复窗口和重复派发。Linux 中继解包后使用 Node 24 执行 `node scripts/smoke-rust-relay.cjs <解包目录>/bridge-relay`，验证隔离数据目录内的配对、鉴权、静态资源、撤销和正常退出。

在 Linux 上运行 `node scripts/smoke-rust-web.cjs` 会启动独立资料目录的真实 `bridge-cli`。原生通知检查使用 HTTP 模拟手机登录，读取普通 GET 的 SSE 首帧和心跳，向合成的 Codex 日志追加完成记录，核对收件箱、聊天书签、设置变更与退出断流。随后 Chromium 和 WebKit 在宽窄视口验证 WebSocket、POST SSE、文件传输和原版交互终端。两份登录分别运行交互和命令作业，按进程启动时间核对关闭标签、停止命令、注销、控制台分离、重新接入和确认停服。Android 生产接收器另由 `cargo run --locked -p bridge-tools --bin test-mobile-events` 验证。见[移动事件运行链](../.agents/notes/implemented/architecture/2026-12-24-rust-mobile-events-runtime.md)。

`scripts/smoke-rust-windows.ps1` 由 `desktop.yml` 的 `rust-windows` 作业在 GitHub 托管 Windows 上执行。它拒绝已有 Rust、Electron 或 Codex 资料的用户环境，校验 ZIP 摘要并执行两轮主窗启动和正常关闭。每轮分别检查进程退出码、监听端口、直接子进程和 Gateway 日志。[验证范围](../.agents/notes/implemented/process/2026-12-23-rust-windows-formal-validation-job.md)

OpenAI-compatible 模型目录的 `env_key` / `env_http_headers` 回归另覆盖 Windows x64 已核验 Codex daemon 环境读取、环境摘要变化失效及非 owner fail-closed；只使用 loopback fixture，不读取真实秘密。详见[守护进程环境认证读取](../.agents/notes/implemented/feature/2026-12-19-rust-codex-verified-daemon-environment.md)。

账号兼容端点回归 `cargo test --offline --locked -p bridge-gateway accounts_route_is_read_only_and_rejects_unsupported_scope_or_quota` 覆盖非 Desktop entry、额度参数和 POST 写入的 fail-closed；当前只把活动 Codex identity 映射为至多一个脱敏只读 `accounts` row，不把它当作已完成账号迁移，也不连接真实账号。

本机 Codex 类型化时间线事件归约由 `bridge-codex` 单元测试覆盖：匹配 thread、只读 allowlist、JSON-RPC request 拒绝、身份缺失、文本大小上限及有界窗口。Gateway `/events` 只在归约事件到达时提前读取授权快照；这不是原生 event replay，也不取代真实 Windows owner/会话验收。

从仓库根目录执行，桌面构建需要相应系统的 Tauri 2 原生依赖。网关和助手可单独构建，不需要安装桌面运行环境。

Rust Codex rollout 文本续页与正文详情：`cargo test --offline --locked -p bridge-codex history::tests::` 和 `cargo test --offline --locked -p bridge-gateway timeline_uses_opaque_rollout_cursors_and_reads_long_message_details`。合成用例覆盖 >100 回合、跨 8 MiB 多页无重漏、页行数/字节上限、游标篡改/跨 thread/文件变化/进程重启失效、旧窗口游标兼容、长正文 version 校验与详情分块；另确认分页与 `/detail` 不启动 app-server。只读范围和未迁移的过程/附件/sync 行为见[Codex rollout 历史续页](../.agents/notes/implemented/architecture/2026-12-17-rust-codex-rollout-history-pages.md)。

```sh
cargo build --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
node scripts/check-rust-boundaries.cjs
# Linux only, with util-linux script(1) and stty
node scripts/smoke-rust-web.cjs
# 在 Linux 隔离网络中验证 HTTPS 设备证明、重启、旧登录确认及撤销
bash scripts/smoke-rust-pairing.sh
# Linux 本机 Claude 新建、继续、审批提问、停止、跨登录交接，使用隔离配置和回环模型服务
# 同时核验待确认通知策略、移动收件箱、ntfy、去重、隐私投影和请求处理后的来源失效
node scripts/smoke-rust-web.cjs --claude-native
# 用解包后的 CLI 验证相同路径
node scripts/smoke-rust-web.cjs --packaged --claude-native
  # 在隔离网络验收官方 Harness，PATH 使用 Node.js 24 和 dsh 0.4.0-rc.2
  unshare -Urn bash -ec '
    ip link set lo up
    ip link add testlan type dummy
    ip addr add 192.168.231.10/24 dev testlan
    ip link set testlan up
    ip route add default dev testlan
    node scripts/smoke-rust-web.cjs --packaged --harness-web
  '
# 校验并解压 CLI 包到 dist/rust-linux/ 后，通过根脚本进入同一测试
node scripts/smoke-rust-web.cjs --packaged

# 在隔离网络中通过真实终端和原版页面验证一次性配对
unshare -Urn bash -ec '
  ip link set lo up
  ip link add cmbtest0 type dummy
  ip addr add 192.168.231.10/24 dev cmbtest0
  ip link set cmbtest0 up
  exec node scripts/smoke-rust-web.cjs --pairing
'
```

浏览器烟测需要 Linux、Node 24、`script`、`stty`、项目 Playwright 依赖和 Chromium/WebKit。脚本在 `.tmp/` 创建合成库，启动随机回环端口，在 1280 和 390 像素视口分别验证登录、打开聊天、禁用发送及 WebSocket/SSE 追加消息。通过原版设置表单调整阈值，用同一工作目录的 App 与 CLI 合成会话核验项目授权、Range 和显式下载。CLI 服务状态从私有 `cli-service.json` 核验，loopback `/api/health` 只验证活动实例；不使用 Bridge 管理命名管道或 Unix socket。测试还确认 Ctrl+C 离开控制台后服务仍存活、重开 CLI 接管相同实例，且只有 S 后 Y 停止服务。助手测试清空子进程 `PATH`，验证标准流读取、越界路径拒绝和帧长度上限。它不连接真实主机。

Linux 桌面生命周期 smoke 由 CI 在隔离 Xvfb/D-Bus 会话中运行：`bash scripts/smoke-rust-linux.sh PATH_TO_DESKTOP`。它确认 Tauri 桌面忽略 Gateway 自启配置、不绑定 HTTP listener、不生成 `gateway.log`，关闭主窗口后进程退出；Linux CLI 的独立持续服务行为由上面的 `smoke-rust-web.cjs` 验收。

macOS 在当前用户已登录的原生桌面会话执行 `bash scripts/smoke-rust-macos.sh PATH_TO_APP`。Swift 夹具按 `HOME` 与 `CFFIXED_USER_HOME` 隔离并复核 Foundation 目录，先检查内嵌 Rust 产品身份，再做两轮原生窗口启动和正常退出。每轮核对精确子进程、映像与 bundle，验证无主进程 TCP listener、无 Gateway 日志及零码退出。原生退出请求成功后仍单独等待进程结束；关闭按钮与键盘快捷键单独记录。辅助功能预检只读，不请求授权。见 [Mac 构建与窗口验收](../.agents/notes/implemented/process/2026-12-23-rust-macos-formal-build-job.md)。

手动测试可在构建后启动 `target/debug/bridge-desktop` 或 Linux 的 `target/debug/bridge-cli`。桌面控制台和 CLI 首次使用都在界面中设置至少 12 字符的密码。只使用新的私有目录，切勿指向现有网关资料。Linux CLI 首次设置 Codex 目录、HTTP 端口和可选私网地址；按方向键或 `Tab`/`Shift+Tab` 切换，验证错误会聚焦到对应字段。默认数据目录为 `$XDG_DATA_HOME/bridge-cli-preview` 或 `$HOME/.local/share/bridge-cli-preview`，默认 `CODEX_HOME` 为 `$HOME/.codex`。`Ctrl+C`、`Q` 或关闭终端只离开 CLI，按 `S` 再按 `Y` 停止网关。端口 `0` 用于隔离测试。修改配置前先停止网关。默认只监听本机，启用局域网仅适用于可信网络，HTTP 不加密。

WSL 下不要在 `/mnt/c` 直接运行 Cargo。使用 `bash scripts/cargo-linux.sh test --locked --workspace` 或 `bash scripts/cargo-linux.sh build --locked --release -p bridge-cli -p bridge-desktop`，脚本把 Cargo 输入、注册表、临时文件和产物放在 Linux ext4 缓存。`npm run verify-notes` 和 Windows Cargo 检查仍可在 Windows 工作树执行。

Codex app-server transport、只读观察、显式 resume/send/stop、原生 Skill 发送、命令/文件审批、模型设置、回执与 session 事件失效可定向运行：`cargo test --offline --locked -p bridge-app -p bridge-codex -p bridge-gateway -p bridge-platform -p bridge-storage -p bridge-desktop`。`bridge-claude`/`bridge-providers` 另覆盖 Claude CLI JSONL 只读列表、分页、归档和文件变化校验。fake subprocess、SQLite 与 rollout 均为合成 fixture；事件用例覆盖只读 allowlist、线程/generation 隔离、JSON-RPC number/string ID 保真、命令/文件审批展示字段与决策限制、pending resolved/turn/thread 清理、并发一次性消费、断线和 lag 后失效。Windows 项目切片测试另覆盖 app-server 项目分页/重复游标、信任过滤、运行时 schema 门控、项目 ID 与目录对象身份绑定、目录替换拒绝，以及 LAN listener 不读取或暴露本机项目。平台测试覆盖 Windows AF_UNIX 路径规范化/长度边界和可用系统上的目录身份；网关生命周期测试确认认证/CSRF、本机 host、拒绝伪造 owner、未恢复 send/stop 拒绝、stop 缺少精确 turn ID 时拒绝和无 socket 不启动运行时。Direct Codex 回归另确认已有 socket 连接失败时不自动启动 daemon，旧 `app-server.pid` 不参与 Rust owner 身份。Windows x64 接线另以 `cargo check --locked --target x86_64-pc-windows-msvc --workspace` 编译。所有这些检查均不连接现有 Codex daemon，也不发送真实消息；真实 Windows owner 探测、resume/turn/start/interrupt/approval/项目创建、端到端事件到 `/api/updates` 刷新、断线恢复和运行中预览替换尚未验收。详细边界见[本机 App 创建与项目关联记录](../.agents/notes/implemented/architecture/2026-12-17-rust-codex-independent-app-creation.md)、[被动观察记录](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-passive-observation.md)、[显式恢复、纯文本发送与精确停止记录](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)、[原生 Skill 发送记录](../.agents/notes/implemented/feature/2026-12-17-rust-codex-skill-send.md)、[原生事件只读失效记录](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-live-invalidation.md)及[命令与文件审批响应记录](../.agents/notes/implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)。

本机 Skill 目录读取回归为 `cargo test --offline --locked -p bridge-codex catalog::tests::native_skills_` 与 `cargo test --offline --locked -p bridge-gateway local_catalog_routes_models_and_skills_without_remote_fallback`。前者验证 `skills/list` 按精确 cwd 归属、忽略 disabled/无效条目、保留错误与路径 SHA-256 ID、搜索/分页、越界 offset 回显及已选 Skill 不受搜索过滤影响；后者验证已认证 API 字段透传、远端 HostId Skill 请求在创建 helper 前拒绝。Rust 当前使用 Unicode 小写归一化而非完整 Python casefold，少数字符折叠结果有差异；目录保持只读，不作为写入授权。原生 Skill 发送另覆盖强刷、ID 解析和回执语义，运行 `cargo test --locked -p bridge-app -p bridge-codex -p bridge-storage -p bridge-gateway`；fake app-server 不连接真实 Codex，也不代替 Windows Tauri 真实发送验收，详见[Skill 发送决定](../.agents/notes/implemented/feature/2026-12-17-rust-codex-skill-send.md)。

Rust 本机 Skill 后端仍由 cargo test --locked --offline -p bridge-desktop codex_session_skills_are_strictly_scoped_and_read_only 覆盖；当前原版桌面 UI 没有新增 Skill 卡片。

Rust Tauri Harness 后端命令由 cargo workspace 单测覆盖；迁移期新增的设置卡片与专属假 DOM 测试已撤回，当前桌面 UI 复用原有 desktop/ 与 web/ 前端。

本机客户端安装清单只保留 Rust 平台层扫描单测；Tauri 原版 UI 不增加客户端安装卡片。

Windows x64 本机 Codex CLI/IDE 项目引用回归在 Linux ext4 工作副本运行：`bash scripts/cargo-linux.sh test --locked -p bridge-domain -p bridge-app -p bridge-storage -p bridge-codex -p bridge-gateway`。Gateway workspace tests 覆盖路径遍历、绝对/畸形路径、符号链接、重复引用、十项上限、只读 list/info/auth 与 LAN 拒绝；Codex fake app-server 测试验证公开 `turn/start` 只收到既有 CLI 文本引用包装；receipt 测试确认不同引用改变请求指纹、同一请求保持 owner 绑定。前端回归 `node --test tests/cli-access-ui.test.cjs tests/attachments-activity.test.cjs tests/workbench-host-files.test.cjs` 覆盖实际 Codex composer capability 透传、引用入口 gating/文案和 project scope。当前 Windows x64 预览包已安装且 Gateway 根路由 200，但没有 owner smoke 或真实会话发送；合成测试不代替这些验收，详见[Rust Codex 项目引用决定](../.agents/notes/implemented/feature/2026-12-18-rust-codex-project-file-references.md)。

Rust Codex 文件附件回归运行于 Windows x64 对应的 Linux ext4 workspace：`bash scripts/cargo-linux.sh test --locked -p bridge-codex -p bridge-gateway -p bridge-platform`。fixture 覆盖私有上传与摘要解析、thread-scoped 路径、图片 `localImage` 输入、附件历史路径脱敏、身份/CSRF/body limit、symlink 拒绝及 send 前 ID 限额；前端上传状态回归为 `node --test tests/attachments-activity.test.cjs`。这些跨平台合成用例不证明 Windows app-server owner 或真实会话收发；平台范围、限制与待验收项见[Rust Codex 文件附件决定](../.agents/notes/implemented/feature/2026-12-19-rust-codex-local-attachments.md)。

OpenAI-compatible Codex API 模型目录与 CC Switch/Magpie 原生路径回归分别运行 `cargo test --offline --locked -p bridge-codex catalog::tests::active_` 和 `cargo test --offline --locked -p bridge-codex api_catalog::tests`。合成 HTTP fixture 覆盖 bearer/header/query 编码、双格式解析、Unicode ID、重定向/响应大小/超时限制、凭据脱敏与 profile 变化失效；它不请求真实 provider，也不替代 Windows Tauri 的 owner 与账号端到端验收。环境变量认证仍等待 Rust 迁移经进程身份核验的 Codex 守护进程环境读取。

`item/permissions/requestApproval` 使用原生 `reason`/`permissions` 投影，浏览器仍只提交 accept/decline decision；Gateway 从该 live request 派生 turn-scoped 原生响应。测试覆盖权限对象校验、拒绝时清空、权限 ID 原样保留、无 turn ID 请求在 turn 完成时清理，以及客户端不能指定 permissions 或 scope。同步 `item/tool/requestUserInput` 与 `tool/requestUserInput` 使用严格问题 ID 覆盖和答案字符串数组，Adapter 转换为 Codex 嵌套答案格式；测试覆盖多选、自由文本、旧方法别名、重复 ID、畸形问题、超长答复及客户端不接受混合 response 形状。对应浏览器展示与请求体回归在 `tests/browser/approval-cards.spec.cjs`；运行 Playwright 仍依赖本机已安装的 Chromium headless shell。

Linux x64 远端助手的合成 SQLite/rollout 边界测试在 Linux 文件系统中运行：`cargo test --offline --locked -p bridge-remote`，或在 WSL 使用 `bash scripts/cargo-linux.sh test --locked --release -p bridge-remote`。当前远端 stdio 协议严格使用修订 16，覆盖列表、分页历史、文件审阅、模型目录、observe、发现诊断、类型化写入与独立终端通道。所有其他修订均拒绝；不保留旧协议回退。`bridge-transport` 的合成契约测试覆盖 Stop typed request/response、无 writer 时返回 Unavailable、ModelCatalog/Observe/DiscoveryDiagnostics、远端 owner false、敏感字段拒绝、失败类别脱敏、短命 proxy generation 省略与失败关闭；`bridge-remote` 测试覆盖稳定状态目录内的 SQLite 回执跨 helper 更新保留、未知结果不重发、请求冲突拒绝与 SQLite 符号链接拒绝。历史 cursor key 仍位于 `$HOME/.cache/codex-mobile-bridge/<helper-version>-<helper-digest>/history/`，权限 0700，`cursor.key` 权限 0600；stop 回执位于 `$HOME/.local/state/codex-mobile-bridge/writes/` 的私有数据库，不写入 Codex home。测试将子进程 `PATH` 设为空，只读 fixture 指定的 Codex home，并拒绝会话目录外 rollout。Linux owner proof 覆盖 `SO_PEERCRED`、进程启动时间、四组 UID、映像身份及当前用户私有 `app-server-control.sock` 符号链接。Gateway 合成测试覆盖已登记 WSL stop、SSH 只读、未知目标不回退本机、匿名标签、并发上限及能力字段。WSL stop 与 Codex socket 链接仍未通过 Windows WSL 真实会话验收。

2026-12-17 在获准 SSH 测试机 `10.17.24.100` 完成隔离 smoke。早先旧版 hello 烟测只发送 `hello` 帧；旧版 Linux x64 release helper smoke 使用空 `PATH`、合成 `HOME`/`CODEX_HOME` 和临时 SQLite/rollout，跨独立进程验证 `HistoryPage` 续页、`HistoryDetail`、缓存密钥 0700/0600 权限及 Codex home 无 cache 写入，两项都未访问该主机真实 Codex 配置、会话或进程，详见[隔离历史分页烟测记录](../.agents/notes/implemented/process/2026-12-17-linux-remote-helper-history-smoke.md)与[隔离 hello 烟测记录](../.agents/notes/implemented/process/2026-12-17-linux-remote-helper-hello-smoke.md)。本次版本 2 helper 实测使用 Windows OpenSSH 与既有 known_hosts，暂存已核验 SHA-256 的 helper 到此前不存在的目标用户私有 version+digest cache，读取 100 条索引记录，再对 Magpie thread 调用 `ModelCatalog`，得到 22 个模型且当前模型匹配；模型 ID 保持字符串。只读 `List`、`config/read` 和分页 `model/list`，不读取聊天正文、不发送写 RPC。退出后删除 helper/cache/cursor key，并核验 cache 父目录不存在。该实测验证 helper 和远端 Codex 原生目录协议，不经过 Gateway HostId HTTP route，也不代表首次部署/升级、SSH Gateway catalog 路由、WSL 或已安装 Tauri 会话验收。

2026-12-17 另用 Windows OpenSSH、既有 known_hosts 及真实受管 HostId，通过临时 Gateway/profile 对同一获准 SSH 主机完成产品只读 API 烟测：Gateway 的 host-scoped 会话列表返回 100 项，历史页返回 10 行并能续到 5 行旧页，正文详情返回 82 字符；当前安装包版本+SHA-256 helper 首先临时放入对应目标用户缓存，烟测后连 helper 与游标密钥一并清理。真实 Codex 写 RPC 未调用，临时 Gateway profile 自动删除。该结果覆盖 Gateway SSH read-only 路由，不代表已安装 Tauri 预览、首次部署确认、远端写入或 WSL 验收。当前代码入口是 `cargo test --locked -p bridge-transport`、`cargo test --locked -p bridge-remote` 和 `cargo test --locked -p bridge-gateway registered_ssh_host_routes_read_only_list_history_pages_and_details_by_saved_alias`；决策与缺口见[SSH 只读远端路由](../.agents/notes/implemented/architecture/2026-12-17-rust-ssh-readonly-gateway.md)。

Windows x64 桌面预览可用 `powershell -ExecutionPolicy Bypass -File scripts/package-rust-windows.ps1` 构建 ZIP，再运行 `powershell -ExecutionPolicy Bypass -File scripts/test-rust-windows-preview-install.ps1`。安装器集成烟测只创建合成旧安装目录与 v5/v6 package 夹具，验证产品/helper 版本分离、transaction v1/v2、备份、逐文件摘要、恢复、崩溃点与回滚，然后清理其 `.tmp/` 夹具；不会改动正式安装或真实网关。测试要求当前用户已安装 WebView2 Evergreen Runtime，实际原位替换另按 [Windows Rust 预览说明](../docs/windows-rust.md) 手动确认并验收。

Windows 登录自启动边界可定向运行 `cargo test --locked -p bridge-platform login_startup`、`cargo test --locked -p bridge-desktop login_startup` 和 `node --test tests/desktop.test.cjs`。平台测试使用内存 Run 项适配器验证当前用户注册值、路径引号、启停回读和不删除其他目标；Tauri 测试验证完整安装 payload 检测、隐藏启动参数和严格保存字段，前端回归确认登录时启动的是桌面控制台而不是 Gateway。测试不会读写实际 HKCU 注册表；Windows x64 MSVC 包构建覆盖实际注册表适配器和正式安装 payload。 `node --test tests/desktop.test.cjs` 还覆盖 Tauri 原版 Overview 外观保留、Gateway/端口/工作台动作门禁，以及无 Gateway 时设备卡片显示空列表而不调用旧设备 API。 `desktop.test.cjs` 同时覆盖原版固定项目/帮助链接的目标白名单；任意 URL、未知目标和 Gateway 地址均拒绝。 `node --test tests/rust-tauri-original-ui.test.cjs` 另校验原 Overview HTML 结构、Tauri 动作门禁与构建清理，不引入新页面。

原生模型目录与活动身份后端仍由 Codex/Desktop 单测覆盖；原版桌面 UI 不新增模型目录按钮。 Tauri 原版概览的账号与额度卡仍沿用旧 `accounts(list/details)` 入口；列表只投影当前 Codex 身份，详情只接受该活动只读 ChatGPT ID 并复核身份后读取原生额度，5 分钟内存缓存按账号与模型失效，不开放账号切换。

profile 快照后端仍由 Codex/Desktop 单测覆盖；迁移期新增的 profile 卡片 UI 已撤回。

Codex 本机历史后端仍由 bridge-desktop 与 bridge-codex 单测覆盖；没有新增概览历史控件。

Codex 本机会话索引后端仍由 bridge-storage 与 bridge-desktop 单测覆盖；原版页面不新增迁移专属会话卡片。

Codex 单会话状态后端仍由 bridge-desktop 单测覆盖；原版页面不新增状态卡片。

Tauri 本机 Git 后端仍由 bridge-providers 与 bridge-desktop 单测覆盖；迁移期 Git 概览卡片已撤回。

Tauri 本机 workspace 后端仍由 bridge-providers 与 bridge-desktop 单测覆盖；迁移期 workspace 卡片已撤回。

Rust 本机 Skill 后端仍由 cargo test --locked --offline -p bridge-desktop codex_session_skills_are_strictly_scoped_and_read_only 覆盖；当前原版桌面 UI 没有新增 Skill 卡片。

### Linux 网关会话数据与原版工作台

`cargo test --locked -p bridge-gateway --lib -- history_sync::recorded_files` 验证版本失效、文件序号、跨会话拒绝、Claude 编辑与回执匹配、未完成回合及上下文证据。`npm run test:browser -- tests/browser/turn-review.spec.cjs tests/browser/display-preferences.spec.cjs` 使用真实 Rust 回环路由和隔离资料验证五种已保存历史、文件选择、缓存修正、历史上下文及会话筛选跨入口同步。

Windows x64 的 `windows_provider_catalogs::questions::isolated_question_survives_native_edit` 需要当前完整 Codex CLI 在 PATH 中。先用 `cargo test --locked -p bridge-desktop --bin bridge-desktop --no-run` 编译，再在短临时目录下直接运行生成的测试 EXE，参数为 `desktop::tests::windows_provider_catalogs::questions::isolated_question_survives_native_edit --ignored --exact --nocapture --test-threads=1`。它使用临时 Codex home 与回环模型，验证另一条连接编辑后的读取、跳过、答复和过期拒绝。

## Rust 后端和云网页

```sh
cargo test --locked --workspace --all-targets --no-fail-fast
cargo run --locked -p bridge-tools --bin python-residual -- --strict
npm run test:boundaries
```

`node tests/browser/cloud-transport.cjs` 需要[独立 PostgreSQL 与本机 VNT 夹具](../docs/cloud-web.md)。驱动等待两个已认证的网关控制连接，运行两种浏览器和两种视口的真实资源检查，另以隔离账号核验登录、登记、重新登记和撤权。

## Node 与浏览器

```sh
npm run test:desktop
npm run test:updater
npm run test:boundaries
npm run test:browser
```

`test:desktop` 通过 `scripts/test-frontend.cjs` 自动递归发现 `tests/` 和 `mobile/tests/` 中 `*.test.js`、`*.test.cjs`、`*.test.mjs`。新增 Node 用例不需编辑长命令清单；资源路径检查包含在该入口。

云服务面板可单独运行 `node --test tests/cloud-desktop.test.cjs tests/cloud-i18n.test.cjs tests/cloud-panel-ui.test.cjs`。
后者在隔离的 Node 模拟 DOM 中执行生产脚本和翻译字典，覆盖登录按钮隐藏、自动服务状态刷新、兑换回执与失败提示、失效凭据下的本机退出、退出回执与旧运行时状态核验、语言切换和账号隔离；不会启动 Electron、浏览器或操作真实云账号。

云面板浏览器回归使用 `npx playwright test -c tests/browser/cloud-panel.config.cjs`，复用上游合成 HTTP 夹具及浏览器配置，独立选择云测试。

宿主与宽窄布局变更可先运行 `node --test tests/host-environment.test.cjs tests/layouts.test.cjs tests/frontend-assets.test.cjs mobile/tests/resources.test.cjs`。这些检查覆盖宿主识别与晚注入、容器分屏边界、样式顺序和原生资源清单，不启动或编译手机 App。布局的真实渲染和窗口变化后状态保留仍需浏览器夹具验证。

[浏览器夹具](browser/README.md) 位于 `tests/browser/*.browser.js`，依赖真实 DOM 或隔离服务，应由相应驱动调用。其中有些文件只定义测试函数，单独加载不会执行断言。本轮将它们与 Node 分开，避免虚增通过计数。

`test:browser` 自动调用启动恢复、聊天历史、草稿隔离、API 表单、输入引用及 Claude/DSH 项目弹窗检查，包含 Chromium/WebKit、1280 px/390 px 四种组合。发送反馈与模型设置回归还覆盖 Claude Code/Cowork、DSH、慢响应、手动输入和真实聊天背景的明暗主题。首次安装开发依赖后运行 `PLAYWRIGHT_BROWSERS_PATH=.local/tools/playwright npx playwright install chromium webkit`；Linux CI 加 `--with-deps`。Windows 可用 PowerShell 设置同名环境变量；配置默认也使用项目内的该目录。Chromium 官方下载暂不可用时，可用本机已有 Chrome：`CMB_CHROMIUM_CHANNEL=chrome npm run test:browser`，报告中注明浏览器来源；CI 默认使用锁定版本运行时。

页面导航恢复定向入口：`node --test tests/api-navigation-cache.test.cjs tests/page-read-recovery.test.cjs`，以及 `npm run test:browser -- --grep 'dismissed navigation|page read recovery'`。浏览器入口实际取消离开确认，并执行生产 API 与 composer 提交处理器，验证正文取消、迟到发送回执、草稿保留、原生后台标志和无重复提交；不会操作真实 Agent。

服务固定绑定隔离 loopback 端口 18279，拒绝复用已占用端口；浏览器请求不访问外部 origin。输出位于 `.tmp/browser-results/`，失败时包含截图和 trace。合成页面检查不替代真实登录后端、客户端协议或手机 WebView 验收。

纳入 [PR #88](https://github.com/try2love/codex-mobile-bridge/pull/88) 后，WebKit 连续资源失败恢复必须通过完整断言，不再保留 `known-baseline` 预期失败豁免。常规检查还覆盖无来源错误、非启动依赖脚本的异常和 Promise 拒绝、可缓存的错误脚本响应；真实必需脚本错误仍须停止依赖执行。详细边界见[启动错误归属记录](../.agents/notes/implemented/bug-fix/2026-10-27-startup-error-attribution-and-cache-retry.md)。

`npm run test:boundaries` 通过 `scripts/check-rust-boundaries.cjs` 检查工作区依赖、运行时隔离与各端入口。

`scripts/smoke-*` 中部分入口启动真实应用或依赖打包产物；运行前先看其头部与 fixture，不把它们作为无副作用的常规单元测试。

## 手机与打包

`mobile/tests/` 中 Java/Swift 用例由 `bridge-tools` 下相应 `test-mobile-*`、`test-ios-*`、`test-android-*` Rust 二进制驱动，可能编译测试程序；只在本次任务允许且环境具备时执行。Web 资源验证不代替 Android WebView 或 iOS WKWebView 的原生交互验证。

PR 的 `change-scope` 使用 `cargo run --locked -p bridge-tools --bin ci-test-scope` 选择检查。具体参数和构建矩阵以 `.github/workflows/` 中当前作业为准。`desktop-tests` 汇总所选结果，签名安装及真机验证另行记录。

Android 后台通知定向验证：`cargo run --locked -p bridge-tools --bin test-mobile-events` 通过真实 JSON 和回环 HTTP 覆盖增量读取、服务重建续收、事件去重、流重置、登录/删除竞态、多电脑隔离与暂停，以及四地址来源选择、禁用时在途响应、重新开启的历史基线；首次运行下载并校验固定版本的 JVM JSON 测试依赖。`cargo run --locked -p bridge-tools --bin test-mobile-notification-permissions -- --android-only` 验证 Android 通知权限、手动后台开关与启动失败回退。两者读取 `JAVA_HOME`。系统服务、锁屏通知、点击跳转与电池行为在 Android 设备或模拟器上另行验收。

Android 更新提醒原生验收：`cargo run --locked -p bridge-tools --bin test-android-app-updates -- --device <已启动设备> --keystore <已有签名文件>`，签名密码由 `CMB_ANDROID_STORE_PASSWORD` 传入。使用独立 `updatenotificationtest` 应用验证首次提醒、跳过/去重、重启、通知权限/频道关闭、聊天不被打断及横向按钮；只清理自己的夹具，不清空现有 Test。省略 `--device` 仅编译夹具。后端配套用例是 `test_release_announcements.py`、`test_mobile_updates.py` 和 `test_cloud_notices.py`。

`cargo run --locked -p bridge-tools --bin test-android-task-notifications` 复用已准备的 JVM JSON 依赖，编译生产通知呈现器并用系统服务替身验证不同事件独立保留、重试去重、点击路由及清理边界；不代表 Android 厂商通知分组或真机点击体验已通过。

`cargo run --locked -p bridge-tools --bin test-mobile-urls -- --android-only` 编译并执行 Android URL 与通知页面复用的边界验证；完整双平台入口还需 macOS 的 Swift 工具链。

iOS 通知回归在 macOS 上运行 `cargo run --locked -p bridge-tools --bin test-ios-events`、`cargo run --locked -p bridge-tools --bin test-ios-notification-routing`、`cargo run --locked -p bridge-tools --bin test-ios-notification-source` 和 `cargo run --locked -p bridge-tools --bin test-ios-notification-sources`，并进入现有移动端 CI 作业。分别覆盖真实 HTTP 的多电脑隔离与生命周期、场景与通知点击去重、来源图标文件在提交通知时仍可读，以及按地址选择提醒、在途回调失效和重新开启的基线。后两项的通知系统类型使用替身，系统授权与实际送达仍需 iPhone 验收。

Android 设置页资源合约：`node --test mobile/tests/settings.test.cjs mobile/tests/resources.test.cjs` 检查浅深色资源对齐、文字对比度及两种宿主的配置声明。原生交互另外验收整行与开关点击、后台服务启停、权限返回刷新、设置页主题作用域、主题持久化与跟随系统、提示吐司、翻译、返回原聊天，以及窄屏和大字体布局。

Android 原生电脑选项菜单：`cargo run --locked -p bridge-tools --bin test-android-gateway-menu -- --adb <已有adb路径> --serial emulator-5556 --apk <本轮Test包> --keystore <同签名密钥> --application-id <Test应用标识>`。签名密码由 `CMB_ANDROID_STORE_PASSWORD` 传入。仅对明确可丢弃的模拟器运行，会清空该模拟器中 Test 的偏好、保存合成连接并授予通知权限；拒绝真机序列号。使用生产 Activity/WebView 检查页面颜色、原生主题回退、系统和逐级返回、晚回调取消、导航与生命周期清理、草稿保留以及通知来源偏好。结果位于 `.tmp/android-gateway-menu-tests/`，不等于真机或真实客户端会话验收。

设置页动效另外检查进入和返回、开关与权限布局、主题弹层及浅深色交叉淡化的中间帧；同时覆盖快速反向操作、系统动画时长为零时的直接呈现，以及关闭窗口后的动画和临时画面清理。
