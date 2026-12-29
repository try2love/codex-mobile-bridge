# Linux Rust 客户端预览

Linux CLI 工作台的文件传输设置使用 `GET /api/file-transfer` 和经 CSRF 校验的 `POST /api/file-transfer`，修改立即影响下一次普通下载与预览下载。点击阈值默认 20 MiB，显式下载仍受每个快照 20 MiB 和两个并发槽限制。当前工作区文件只对已登录的本机入口开放，按 CLI/IDE 会话项目目录读取。参见[文件传输策略](../.agents/notes/implemented/feature/2026-11-30-bounded-directory-upload-policy.md)。

Linux CLI 的 Rust Gateway 接受原生手机通过普通 GET 订阅 /api/updates。客户端在收到变化信号后读取收件箱，按会话或客户端确认已读。服务每两秒检查本机 Codex 最近的 100 条未归档会话，每轮至多读取八份日志增量。首次读取建立静默基线，后续匹配的任务完成记录触发通知。已恢复的会话另有原生实时审批和完成回调。两种来源共用聊天策略、手机收件箱和 ntfy、Bark、PushPlus、Webhook 的去重账本。历史 attention、其它桌面客户端、入口地址、安全封禁、移动 push、云通知及 iOS/HarmonyOS 后台投递仍待迁移。Windows Tauri 仅提供本机通知设置和测试。详细范围见[Rust Gateway 实时第三方通知运行链](../.agents/notes/implemented/architecture/2026-12-24-rust-gateway-live-notification-runtime.md)与[Rust/Tauri 本机通知配置运行链](../.agents/notes/implemented/architecture/2026-12-24-rust-tauri-notification-config-runtime.md)。

正式桌面工作流另有 `rust-linux` 矩阵，在 x64 与 ARM64 runner 上执行 Rust workspace 边界、格式、Clippy、测试、原版桌面前端回归、桌面与 CLI 包校验；CLI 在无图形环境执行 `--version`，x64 桌面做无 Gateway listener 的 Tauri smoke。该 job 不安装 Python、Electron 或 PyInstaller，产出独立的 `desktop-Linux-<arch>-rust` artifact。旧 `linux` job 仍负责尚未迁移的 Electron/Python 正式包与发布契约，不能把两类 artifact 混称。
按架构选择 `x64` 或 `arm64`。`bridge-cli` 包含 Rust Gateway 和 Web 工作台；`bridge-desktop` 只提供 Tauri 本机命令宿主，不包含或启动 Gateway。每个压缩包只有一个用户入口程序；Linux CLI 和桌面包各自附带同架构的内部 SSH helper 及其摘要清单。运行时无需 Python、Node.js、Electron 或 Rust 工具链。

本版支持密码登录、本机 Codex 会话列表、最近文本历史和变化订阅，以及当前环境选定 Claude CLI profile 的保存历史读取。Rust Tauri 桌面实现还支持本机 Claude CLI 新建、明确恢复、纯文本发送、停止、模型目录读取和[单次工具审批及提问回应](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)；WSL Debian x64 使用原生 Claude Code 2.1.358 与本机模拟模型服务验证了[新建、恢复、发送及提问回应](../.agents/notes/implemented/feature/2026-12-21-rust-tauri-claude-session-create.md)，Linux 桌面窗口内的会话交互另验。本机管理入口的 Codex CLI 和 IDE 项目可使用[交互终端](../.agents/notes/implemented/feature/2026-12-28-rust-linux-workbench-pty.md)。打开原版工作台的终端标签后，目录与环境会随同一个 Shell 保留。关闭标签、退出登录或确认停服会回收该终端。交互终端闲置一小时后关闭，独立命令面板每条命令最长运行三十分钟。Linux CLI Gateway 也承载原版移动更新的检查、准备、状态和 Android APK Range 下载，固定 GitHub 发布源、大小与 SHA-256 校验、缓存并发和重定向白名单由 Rust 执行。移动事件游标、已读确认、Rust Codex 审批/完成事件和发布提醒快照已接入；云事件中继和 iOS/HarmonyOS 后台投递仍在迁移中；Windows Tauri 继续不启动 Gateway、不监听 HTTP。Linux x64 和 ARM64 的 `bridge-cli` 包各自携带同架构 SSH 助手。已登记的 HostId 可以读取远端列表、历史、模型目录和运行状态。助手缺失或校验失败时，网关拒绝该主机的读取。ARM64 实机、WSL、远端写入、审批和云接入待验收。首次交互式 `bridge-cli` 若发现旧 Electron `bridge-location.json`，会先显示 Y/N 迁移提示；确认后只迁移受支持的基础 Profile 字段并保留旧目录。账号、凭据、绑定、历史、通知和运行状态不迁移，后台 CLI worker 不扫描旧目录。没有有效 pointer 时照常 Setup；请保留旧安装及资料，直至其他业务数据另行迁移。

本地 Rust 打包使用 `npm run build:cli:linux` 和 `npm run build:linux`（显式别名 `build:linux:rust`）；旧 Electron/Python 打包仅保留为 `build:linux:legacy`，正式旧 job 会显式调用它。源码打包仍使用 `npm run build:cli:linux` 和 `npm run build:linux:rust`；两者经 `scripts/cargo-linux.sh` 在 Linux 文件系统副本中构建，WSL 不在 Windows 挂载下运行 Cargo。打包文件保留在 WSL/Linux ext4 副本的 `dist/rust-linux/` 下，命令会输出其绝对路径。打包固定本机架构对应的 GNU Linux target，拒绝冲突的 `CARGO_BUILD_TARGET`，并核验 ELF 机器类型与包名架构；不支持通过目标环境变量交叉打包。

## 本机 Claude Code CLI

默认可打开当前配置目录的保存历史。需要从本机工作台新建或继续对话时，用 `CMB_CLAUDE_CLI_CONTROL=1 bridge-cli` 启动服务。若原服务已经运行，先在控制台按 S 和 Y 停服，再用新环境启动。重新打开控制台只会接回原服务。

在回环地址登录后，选 Claude Code，点「新建聊天」。从本机未归档的 CLI 历史中选择项目，填写首条消息。模型列表来自本次登录在同一项目中已连接的空闲会话。也可以手动输入模型。点击「创建并发送」后，服务核对 CLI 实际采用的模型和思考强度，再发送首条消息。结果待核对时，先到原生 Claude 查看该项目的历史。

登录网关的回环地址，打开 Claude Code 下的本机会话，点「继续会话」。服务核对账号、工作目录、原权限模式和正在运行的 CLI 登记。当前登录可在空闲时发送文字，任务期间可单次允许或拒绝工具、回答原生问题、停止当前任务。退出登录会释放该登录的执行者。其他登录和远端入口按保存历史权限读取。见[本机会话控制](../.agents/notes/implemented/feature/2026-12-28-rust-linux-claude-session-control.md)。

## SSH 上的 Claude 历史

在 CLI 控制台按 H 选择已登记的 SSH 主机并确认安装随包助手。登录原版工作台后打开 Claude 列表，本机结果先显示，远端会话带主机标签。助手按 SSH 用户的 `CLAUDE_CONFIG_DIR` 或系统主目录下的 `.claude` 读取。切换或撤销登记后需重新加载。远端仅提供保存记录和历史同步，工作区文件读取、通知设置及会话控制都需要各自的本机授权。详见[受管 SSH 只读助手](../.agents/notes/implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)。

## 本机保存历史

在 Codex 聊天的“工作区”中打开“子智能体”，可按父子关系查看最多 128 个已保存的任务。选择一项可查看最近十轮记录和最后保存的状态。查看任务不会恢复会话。SSH 读取需要在控制台部署随当前版本提供的助手。[任务读取范围](../.agents/notes/implemented/feature/2026-12-28-rust-codex-subagent-history.md)

在项目目录启动 `bridge-cli`，按 `W` 核对本机 `dsh`、工作目录和独立资料目录，按 `Y` 启动 Harness 官方 Web。手机登录该网关后从原版工作台点“Harness 官方 Web”或打开 `/harness/`。退出登录会断开该设备。再次按 `W`、`Y` 可停止本次启动的服务及其任务。官方 Web 和下面的插件聊天分别授权。

在已登录的回环管理页打开 Harness 聊天，点击“继续”后可按插件能力选择模型和思考强度、发送消息、引用项目文件、添加图片、处理审批与提问或停止任务。只查看历史和接收通知不会恢复会话。聊天通知可分别设置审批提醒和任务完成提醒。切换档案、重新登录或绑定过期后需要再次点击“继续”。

读取 DeepSeek Harness 时，先在原客户端加载 Bridge 插件。启动网关服务时用 `CMB_DSH_BINDING` 指定该档案的绑定文件，例如 `CMB_DSH_BINDING="/home/me/.deepseek/profiles/default/codex-mobile-bridge/binding.json" bridge-cli`。请按实际档案路径替换示例。登录本机回环地址，在客户端管理页启用 DeepSeek Harness 即可读取聊天、工具过程和历史图片。换档案时先停用，在控制台显式停止服务，再用新路径启动并启用。详见[显式绑定与历史读取](../.agents/notes/implemented/feature/2026-10-28-dsh-generic-plugin-binding.md)。

从本机登录网关，在客户端管理页启用 ZCode 或 Antigravity。ZCode 读取当前用户的任务索引和 CLI 库。Antigravity 按 App、IDE、CLI 分列来源，读取每个来源最近 300 条顶层会话和单个不超过 32 MiB 的日志。原版聊天页提供翻页、工具过程与正文读取。项目文件预览限本机管理入口。更换来源目录后，先停用再启用以核对新目录。详见 [Antigravity 历史](../.agents/notes/implemented/feature/2026-11-10-antigravity-native-integration.md)和 [ZCode 历史](../.agents/notes/implemented/feature/2026-11-03-zcode-saved-history.md)。

### Antigravity 继续会话与排队

在本机管理页启用 Antigravity，打开原客户端里的目标聊天，在工作台点「继续会话」。在线时可以回复原生审批、停止任务、选择模型，以及在空闲时发送文本与原生指令。

需要排队和工具审批时，在运行中的 CLI 控制台按 A，再按 Y 确认安装当前用户的 Hook。在原客户端重新加载插件，当前回合收到回调后即可使用「完成后发送」「补充当前任务」和权限选择器。工具默认交给电脑端处理，选择自动允许还需确认一次。再次按 A、Y 可以停用插件。切换账号、停止任务或重新接入后，请先核对原聊天和待发消息。

## CLI 版

`bridge-cli` 是 Linux 的 Ratatui 交互版。它使用系统的 glibc、libgcc 和数学库。以下命令以 x64 包为例，在压缩包和校验文件所在目录执行。首次运行会在界面里设置 Codex 目录、监听端口、可选的局域网地址和登录密码；`CODEX_HOME` 默认是 `$HOME/.codex`，也可在首次配置中修改。若 Rust 资料尚未初始化且 `$XDG_CONFIG_HOME/codex-mobile-bridge-desktop/bridge-location.json`（缺省 `$HOME/.config`）指向可核验的旧 Gateway 资料，CLI 会先显示独立确认屏。按 Y 后只导入旧 `config.json`、`desktop.json` 与受支持语言文件中的 Codex 目录、端口、LAN 私网接口、语言及 PBKDF2 登录验证器；按 N 或 Esc 继续新建设置。确认时会重新解析并绑定同一 pointer 与源路径；源变化、链接、缺失或损坏时不导入。旧资料保留，Rust Profile 仍单独位于 `bridge-cli-preview`；不复制账号/凭据、绑定、会话历史、通知、客户端设置或 Gateway 运行记录。后台 worker 不扫描旧桌面位置。按 `↑`/`↓` 或 `Tab`/`Shift+Tab` 切换配置项，验证失败时界面会返回对应字段，允许修改后重新保存。

```sh
sha256sum -c bridge-cli-linux-x64.tar.gz.sha256
tar -xzf bridge-cli-linux-x64.tar.gz
cd bridge-cli-linux-x64
./bridge-cli
```

从源码树启动时，把已校验的压缩包解压至仓库的 `dist/rust-linux/`，保留顶层目录和其中的 `resources/`。在仓库根目录运行 `./start-linux.sh --cli` 进入同一控制台，运行 `./start-linux.sh` 打开已解压的 Tauri 桌面。脚本按当前 CPU 架构选择 x64 或 ARM64。服务运行期间保留原 CLI 可执行文件，换包前请用原程序正常停服。

启动后界面会显示访问地址、PID 和实例标识。在本机打开回环 HTTP 地址，用初始化的用户名和密码登录。按 `Ctrl+C`、输入 `Q` 或关闭终端只退出当前 Ratatui 控制台，后台网关继续运行；再次执行 `./bridge-cli` 会接管同一个网关。输入 `S` 再输入 `Y` 才会停止网关。停止后输入 `R` 可以重新启动。后台网关只接受同一用户和同一 `bridge-cli` 程序的管理请求。

按 `D` 管理直连设备。用方向键选中设备，按 `U` 查看用量、`N` 改名、`X` 撤销登录或 `B` 封禁和解封 IP。按 `A` 编辑允许名单，按 `F` 编辑手动封禁名单，确认保存后不符合规则的设备会立即退出。

首次配置已启用局域网地址时，在设备页按 `P` 选择手机可访问的地址，再按 Enter 生成一次性链接。在支持证书引导的手机端打开完整的 HTTPS 链接。浏览器需要信任该网关的证书。链接五分钟内有效，同一入口重新生成时旧链接失效。按 Esc 撤销未使用的链接。已登录的手机可按 `R` 刷新后选中，再按 `X` 和 `Y` 撤销登录。

默认只监听本机。首次配置中可输入一个或多个当前可用的本机私网 IPv4 地址，以逗号分隔；界面同时列出检测到的候选地址。私网地址使用 HTTPS，网关在当前资料目录保存独立 TLS 根并按地址签发服务器证书。明文入口仅处理无 Cookie 的证书引导请求。端口 `0` 让系统选择可用端口，实际地址以界面为准。程序不提供 `serve` 命令，运行 `bridge-cli` 直接进入交互控制台。

同一 Rust 资料目录的旧可信手机首次补绑时，在控制台按 `D`、`R`，选中等待确认的设备。按 `C` 输入手机显示的六位码，按 Enter 后用 `Y` 确认。确认申请五分钟内有效。导入旧 Python 基础配置的手机需重新配对。

## 桌面版

原版桌面更新页可查询和校验下载对应架构的 Rust 桌面归档。下载缓存位于独立的桌面资料目录，`bridge-cli` 网关和远端助手的升级由各自入口管理。详见[桌面更新](desktop-updates.md#rusttauri-桌面)。

`bridge-desktop` 使用 Tauri 2，依赖图形会话、GTK 3、WebKitGTK 4.1、Ayatana AppIndicator 和系统托盘支持库。桌面包只携带内部助手和本机命令宿主，不包含或启动 Gateway，不监听 HTTP，也不创建 Bridge 管理 IPC（命名管道或 Unix socket）；Codex 原生 `app-server-control.sock` 仅作为客户端协议端点，用于连接既有 Codex owner，不是 Bridge 管理通道。桌面只执行本机配置和 Codex 命令。先用 `sha256sum -c bridge-desktop-linux-x64.tar.gz.sha256` 核对文件，在解压目录运行 `./bridge-desktop`。需要手机或 Web 服务时请运行下面的 `bridge-cli`。

关闭桌面窗口或使用“Bridge → 退出应用”会取消待处理的本机命令、清理 Bridge 自己启动的 Codex proxy 与 Claude CLI，并结束整个 Tauri 程序；不会留下服务实例、Gateway listener、Bridge 管理 IPC 或 Bridge 启动的 CLI runtime。清理只关闭 Desktop 持有的 subprocess，不结束用户已有的 Codex App、CLI 或 Codex thread owner。需要在退出图形会话或终端后继续提供网页时，运行 `bridge-cli`，它是 Linux 上唯一脱离交互控制台继续运行的服务方式。CLI 通过资料目录中的固定 `flock` 锁文件、原子状态记录和 pidfd 安全停止后台进程，不创建本机 Unix socket；Ctrl+C、Q 或关闭终端只结束交互控制台，只有 CLI 中 S 后 Y 才停止网关。

## 新建本机 Codex 聊天

在本机回环地址登录工作台，用原版新建表单选择 App 或 CLI。CLI 可选择已有 CLI 聊天所在的项目或单独登记的目录。指定模型或新建 CLI 聊天需要已运行的 Codex 原生服务。若模型目录或项目身份变化，请刷新列表再选择。创建结果未确认时，先查看会话列表和原请求回执。局域网入口只可按默认设置创建独立 App 聊天，受管 SSH 仅供读取。

## 在 Linux 控制台部署 SSH 助手

使用与目标主机同架构的 CLI 包。先核对压缩包来源和 SHA-256，在当前 Codex 目录登记 SSH 主机，并在终端核对主机密钥。连接使用现有 OpenSSH 配置和非交互认证。

1. 网关运行后按 H。用 ↑ / ↓ 选主机，按 Enter 查看名称、别名、HostId、系统、架构、版本和完整 SHA-256。终端显示不全时先放大窗口。
2. 核对目标后按 Y，或按 N / Esc 取消。确认有效期为十分钟。程序再次核验当前网关、主机登记和包内助手，任一变化均需重新核对。
3. 助手安装到目标用户的 `~/.cache/codex-mobile-bridge/<版本>-<SHA-256>/bridge-remote`。同一版本和摘要通过文件与权限检查后可复用。看到安装或复用成功时，助手已返回匹配平台、架构与版本的握手。部署中离开控制台或结果未知时，请先核对目标状态。

网关启动时固定随包助手的摘要。更换 CLI 包后，若控制台提示摘要不匹配，请先在原控制台确认停服，再从新目录重启。停止网关会断开手机访问。网页只读请求仅调用已部署的助手。详见[部署和验证边界](../.agents/notes/implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)。

## Linux 远端助手构建导出

CLI 和桌面归档都带有匹配本机架构的 `resources/remote/bridge-remote-linux-<arch>/`，包含助手程序和 `bridge-remote.manifest.json`。后台进程从自己的可执行文件定位此目录。资源校验失败时，本机网关仍可正常启动，远端读取会报告助手不可用。

在 x64 Linux 或 WSL 中运行 `bash scripts/cargo-linux.sh package-linux remote`。WSL 下该入口仍将源码副本、Cargo 缓存、临时文件和编译产物留在 Linux 文件系统；只把最终 `bridge-remote` binary 及其 manifest 导出到工作树 `.local/remote-helper/linux-x64/`。manifest 的 SHA-256 和文件大小用于完整性核验，不代表发布签名或来源认证。

导出前可在同一 WSL 环境运行 `cargo test --locked -p bridge-remote`；导出后用 `sha256sum .local/remote-helper/linux-x64/bridge-remote` 对照 `bridge-remote.manifest.json` 的 `sha256`，并检查其 `version`、`platform` 与 `architecture`。此入口构建当前 Linux 架构的 helper，不上传、不安装、不部署到 SSH 主机，也不启用远端 Gateway 路由；当前不导出 Linux ARM64 或 macOS helper。

本地 `build:linux` 入口已指向 Rust（显式别名 `build:linux:rust`）；旧 Electron/Python 打包仅保留为 `build:linux:legacy`，正式旧 job 会显式调用它。
Rust desktop/CLI jobs also emit `rust-update-candidate.json` for the desktop archive (CLI archives are not updater assets). It is unsigned candidate metadata only (`updaterReady:false`) and is not consumed by the application updater or the legacy `bridge-update.json` signer.
