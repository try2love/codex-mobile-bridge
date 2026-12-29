# 验证入口

测试应匹配改动的功能和平台。源码测试不等于已经编译、安装或在三个系统上完成真实客户端联调。

## Rust 客户端预览

设置 `CMB_TEST_CODEX` 为本机 Codex 可执行文件的绝对路径，执行 `cargo test --locked -p bridge-codex catalog::catalog_smoke::isolated_api_catalog -- --exact --ignored`。夹具用独立资料目录启动原生 stdio app-server，向本机模拟上游核对 OpenAI 和 CC Switch 两种模型目录、认证头、隐藏模型和凭据脱敏。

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
node scripts/smoke-rust-web.cjs --claude-native
# 用解包后的 CLI 验证相同路径
node scripts/smoke-rust-web.cjs --packaged --claude-native
  # 在隔离网络验收官方 Harness，PATH 使用 Node.js 24 和 dsh 0.4.0-rc.1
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

Linux x64 远端助手的合成 SQLite/rollout 边界测试在 Linux 文件系统中运行：`cargo test --offline --locked -p bridge-remote`，或在 WSL 使用 `bash scripts/cargo-linux.sh test --locked --release -p bridge-remote`。当前远端 stdio 协议使用版本 5 帧，支持 Hello、List、History、HistoryPage、HistoryDetail、ModelCatalog、Observe、DiscoveryDiagnostics 和精确 Stop，并拒绝版本 1–4 helper 帧；不保留旧协议回退。`bridge-transport` 的合成契约测试覆盖 Stop typed request/response、无 writer 时返回 Unavailable、ModelCatalog/Observe/DiscoveryDiagnostics、远端 owner false、敏感字段拒绝、失败类别脱敏、短命 proxy generation 省略与失败关闭；`bridge-remote` 测试覆盖稳定状态目录内的 SQLite 回执跨 helper 更新保留、未知结果不重发、请求冲突拒绝与 SQLite 符号链接拒绝。历史 cursor key 仍位于 `$HOME/.cache/codex-mobile-bridge/<helper-version>-<helper-digest>/history/`，权限 0700，`cursor.key` 权限 0600；stop 回执位于 `$HOME/.local/state/codex-mobile-bridge/writes/` 的私有数据库，不写入 Codex home。测试将子进程 `PATH` 设为空，只读 fixture 指定的 Codex home，并拒绝会话目录外 rollout。Linux owner proof 覆盖 `SO_PEERCRED`、进程启动时间、四组 UID、映像身份及当前用户私有 `app-server-control.sock` 符号链接。Gateway 合成测试覆盖已登记 WSL stop、SSH 只读、未知目标不回退本机、匿名标签、并发上限及能力字段。WSL stop 与 Codex socket 链接仍未通过 Windows WSL 真实会话验收。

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

## Python 后端

从仓库根目录，使用已有项目环境运行：

```sh
python -B scripts/test-backend.py --source-only
python -B scripts/test-backend.py --source-only -p 'test_desktop_discovery.py'
python -B scripts/test-backend.py --source-only -p 'test_platform_architecture.py'
python -B scripts/test-backend.py --source-only -p 'test_resource_layout.py'
```

`--source-only` 明确跳过六个原生夹具类：Claude 的 Swift Console 选择器、macOS 桌面会话检查、Windows 窗口选择器，以及 Windows Codex 退出、强制退出和 Explorer 启动器验证。这些夹具可能编译或执行原生程序；纯 Python 的平台模拟与安全检查仍运行。省略该选项与完整 unittest discovery 等价，会按当前系统和环境运行原生测试。平台、可选依赖和原生 SDK 的跳过项会在结果中列出。现有 CI 保留各平台完整 discovery。

HTTP、中继、IPC、mailbox 等测试使用本机隔离监听和合成数据，需要允许测试进程绑定 loopback/Unix socket。受限执行环境的 EPERM 不是功能通过，也不能隐藏为产品跳过。共享中继测试需要现有 `requirements-relay.txt` 环境；测试脚本自身不安装依赖。

云中继与预览加密测试还需要其中的 `noiseprotocol`；macOS 云账号复用已有 `cryptography` 私有容器，其他系统及 macOS 显式旧登录迁移使用 `requirements-desktop.txt` 中的 `keyring`。`test_cloud_credentials.py` 从生产桌面入口覆盖新登录与恢复零钥匙串调用、显式旧登录迁移、未知刷新请求、损坏与权限保护，以及成套更新备份恢复。云回归使用合成账号和隔离回环监听，不访问真实云账号或真实钥匙串。

| 修改范围 | 主要测试文件前缀 |
| --- | --- |
| 账号、额度、模型 | `test_account*`、`test_api_catalog*`、`test_saved_account*`、`test_remote_catalog.py` |
| 客户端发现/启停 | `test_client_*`、`test_desktop_discovery*`、`test_desktop_idle*` |
| Claude/DSH | `test_claude_*`、`test_deepseek_*`、`test_desktop_sessions*` |
| 认证/配对/网络 | `test_auth*`、`test_pairing*`、`test_login_security*`、`test_shared_relay*`、`test_network*`、`test_http_proxy.py` |
| 会话与发送/授权 | `test_bridge*`、`test_cli_bridge_integration.py`（Direct Codex 只读历史及旧 API 返回通用 404 的无兼容契约；旧 Python Direct 连接、写入、恢复和创建行为已物理删除）、`test_codex_app_server.py`、`test_codex_cli_session.py`（Hosted 共享 RPC/state fixture 与账号 daemon 状态核验，不代表 Python Gateway Direct 接入能力）、`test_desktop_*`、`test_goal_*`、`test_permissions*`、`test_timeline*` |
| 文件/终端 | `test_workspace*`、`test_download_ranges*`、`test_*terminal*` |
| 云账号、连接、通知与 HTTP 转发 | `test_cloud_*.py`、`test_http_forwarding.py` |
| 目录与资源边界 | `test_platform_architecture.py`、`test_resource_layout.py`、`test_web_assets.py` |

测试名仍保持在 `tests/` 顶层，方便按前缀发现并复用既有夹具。平台测试的模拟结果不能替代对应操作系统的实机结果。

Windows 打包时会校验并携带微软 ConPTY 与配套 OpenConsole，以支持 Windows 10 的终端鼠标/触摸事件；不替换系统组件。源码验收可先运行 `cargo run --locked -p bridge-tools --bin bundle-conpty`，再运行 `python -B -m unittest discover -s tests -p test_windows_terminal.py -v`。未准备组件的源码环境沿用系统 ConPTY，鼠标专项用例会明确跳过。指定 `CMB_TEST_RUNTIME` 为打包网关 EXE 后，同组测试会加载它旁边 `_internal/conpty` 的组件，验证鼠标模式、点击坐标、VT 输入与中文，以及原有目录、尺寸、Ctrl+C、重连和关闭行为。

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

`npm run test:boundaries`（`cargo run --locked -p bridge-tools --bin check-boundaries`）与 `cargo test --locked -p bridge-tools --test check_boundary_rules` 运行 Python 语法导入边界检查。[历史例外](../docs/architecture/dependency-exceptions.json) 精确到文件和符号，禁止通配放行；移除旧依赖必须删除对应例外。检查不执行应用，无法推断变量拼接的动态 import；原有平台选择、资源路径及共享脚本测试继续保留。

`scripts/smoke-*` 中部分入口启动真实应用或依赖打包产物；运行前先看其头部与 fixture，不把它们作为无副作用的常规单元测试。

新版 Codex Desktop 接入的定向入口为 `test_hosted_desktop.py`。`python3 -B scripts/smoke-hosted-desktop.py --codex <已安装原生运行时绝对路径>` 在 `.tmp/` 新建私有配置，以真实原生执行器和 loopback 模型验证生产 Bridge 的历史读取、发送、中断、审批取消及同一执行器重连。该入口不连接用户的 App、账号或正式 daemon；原 App 启动握手、真实 GUI 同步与 Windows 成品另行验收。

Codex 初始化连接使用 `test_desktop_runtime_accounts.py`、`test_client_lifecycle.py` 和 `test_hosted_desktop.py` 验证同一初始化事务、实时连接证据、任务保护与过期通道；`test_codex_desktop_runtime.py` 和 `test_hosted_desktop.py` 还覆盖新增启动参数、字段、消息类型和通知后保留既有读取与发送，不使用 App 版本白名单。浏览器 `critical.spec.cjs` 会实际执行 `codex-initialization.browser.js`，检查远程与桌面网关的按钮、确认、取消零请求和在途操作去重；合成请求不会初始化真实 Codex。

Linux 的定向源码入口为 `test_codex_linux_desktop.py`，覆盖已解包 Electron 布局、PATH 启动器、XDG 用户菜单入口、退出进程识别及原文件保全。`python3 -B scripts/smoke-codex-linux-launch.py --area <独立临时目录> --application <真实GUI路径> --cli <原生CLI路径> --desktop <系统desktop文件>` 在已有图形会话中，以独立 home/userData 和 XDG 目录连续两次执行 `gio launch`、核验原生列表和正常退出；不改系统菜单或退出原 App。该入口需要真实 GUI 环境变量，不适用于尚未支持的 AppImage。

Windows 的定向源码入口为 `test_codex_windows_ordinary_launch.py`。`python -B scripts/smoke-codex-windows-launch.py --area <独立临时目录>` 需要 .NET Framework 编译器和用户交互桌面，实际验证 Explorer 环境继承、主进程/utility host、独立下载 CLI 与原生只读连接。普通 SSH 会话 0 不能替代交互桌面；可在获准后使用该用户的临时交互任务执行。测试暂时登记并恢复用户 `CODEX_CLI_PATH`，不替换正式网关或 Codex 安装包。可选 `--application <已安装GUI路径> --cli <原生CLI路径>` 使用安装副本、独立配置测试真实 GUI；只清理测试拥有的副本，不扩大产品退出权限。源码及原生夹具通过不等于完整 Windows 安装器、旧版 GUI 或注销重登验收。

初始化回归同时覆盖共享中继的 `/api/clients` 显式请求；账号接口仍不允许经过中继。客户端列表与远程应用管理在已连接时保留“重新初始化连接”，在途事务去重。平台原生结果见[Windows/Linux 接入记录](../.agents/notes/implemented/feature/2026-11-22-codex-windows-linux-ordinary-launch.md)，不能由 macOS 或合成浏览器结果代替。

macOS 普通启动的源码回归为 `test_codex_ordinary_launch.py`。原生分派器编译后，`python3 -B scripts/smoke-codex-ordinary-launch.py` 使用独立合成 App 实际验证 Launch Services 环境继承、安装/profile 分派及缺少网关时的原生透传。它临时设置并恢复当前用户的 `CODEX_CLI_PATH`，不启动真实 Codex，不读取账号、不发送模型消息；不随纯源码 discovery 自动执行。

原生侧边聊天使用 `test_native_side_chat.py`、`test_store.py` 和浏览器的 `native-side-chat.spec.cjs` 验证持久化创建、父子归属、标准聊天路由与关闭视图不删除。旧 `test_side_chat.py` 中保留临时运行时回归，仅保护升级前已打开的旧页面；新增侧边聊天不再使用该运行时。独立侧边输入区和附件 UI 夹具已移除，现复用标准会话的相应用例。

`node scripts/smoke-wsl-app-ui.cjs` 是迁移前 Python Web 的隔离 UI/表单 fixture：它只验证浏览器呈现的旧 WSL 登记、新建与分页流程，不代表这些 Codex 会话功能仍受支持。Windows Rust 预览当前只读 WSL 范围与真实/合成验证边界见[WSL 迁移状态](../docs/windows-rust.md#wsl-迁移状态)。脚本使用独立 Edge 配置和合成 API，不连接真实网关、WSL 或 Codex。

Python Gateway Direct Codex 的回归入口为 `python -B scripts/test-backend.py --source-only -p 'test_cli_bridge_integration.py'`。退休契约覆盖只读历史、不调用 attach/observe/native RPC/create，service 写操作失败关闭，旧 HTTP reconnect/network/archive/delete/organization URL 返回通用 `404` 且没有退休错误码；该测试不连接用户 Codex daemon、SSH 主机或真实会话。Rust Direct Codex 连接、owner、resume/send/stop/approval 的独立合成回归见本节 Rust 预览说明，不以旧 Python CLI fixture 代替。

独立运行时副本回归使用 `test_codex_runtime_peers.py`、`test_codex_runtime_selection.py` 和 `test_codex_startup_probes.py`。`scripts/smoke-codex-retained-peer.py` 需在 Windows 冻结为 onedir 后，在获准的交互桌面以 `--area <全新隔离目录>` 运行，实际检查两条命名管道、不同安装路径、内容升级、无关副本拒绝及恢复连接。它使用合成原生执行器，不读取真实 Codex 配置或修改登录环境，也不代表真实 App GUI 验收。临时交互任务遵守上文授权与清理边界。

## 手机与打包

`mobile/tests/` 中 Java/Swift 用例由 `bridge-tools` 下相应 `test-mobile-*`、`test-ios-*`、`test-android-*` Rust 二进制驱动，可能编译测试程序；只在本次任务允许且环境具备时执行。Web 资源验证不代替 Android WebView 或 iOS WKWebView 的原生交互验证。

`scripts/gateway-resources.json` 与源路径测试保证清单一致，但冻结导入、签名、安装和更新必须在获准打包后、目标系统上另外验证。不要根据 macOS 单机测试宣称 Windows/Linux 已实机通过。

PR 的 `change-scope` 使用 `scripts/ci-test-scope.py` 分别选择后端、UI 资源、Node、浏览器、Android、iOS 和移动更新检查；纯 CSS 不运行后端、桌面逻辑或原生编译。未知路径、依赖、工作流与公共清单保守全量。`desktop-tests` 只负责显式汇总所选结果，不将失败、取消或意外跳过当作通过。主分支推送、版本标签与手动触发保持完整检查；普通分支推送由 PR 事件覆盖，避免重复全量。Android 可选 FCM 配置及通知真机行为仍单独验收。

Android 后台通知定向验证：`cargo run --locked -p bridge-tools --bin test-mobile-events` 通过真实 JSON 和回环 HTTP 覆盖增量读取、服务重建续收、事件去重、流重置、登录/删除竞态、多电脑隔离与暂停，以及四地址来源选择、禁用时在途响应、重新开启的历史基线；首次运行下载并校验固定版本的 JVM JSON 测试依赖。`cargo run --locked -p bridge-tools --bin test-mobile-notification-permissions -- --android-only` 验证 Android 通知权限、手动后台开关与启动失败回退。两者读取 `JAVA_HOME`。系统服务、锁屏通知、点击跳转与电池行为在 Android 设备或模拟器上另行验收。

Android 更新提醒原生验收：`cargo run --locked -p bridge-tools --bin test-android-app-updates -- --device <已启动设备> --keystore <已有签名文件>`，签名密码由 `CMB_ANDROID_STORE_PASSWORD` 传入。使用独立 `updatenotificationtest` 应用验证首次提醒、跳过/去重、重启、通知权限/频道关闭、聊天不被打断及横向按钮；只清理自己的夹具，不清空现有 Test。省略 `--device` 仅编译夹具。后端配套用例是 `test_release_announcements.py`、`test_mobile_updates.py` 和 `test_cloud_notices.py`。

`cargo run --locked -p bridge-tools --bin test-android-task-notifications` 复用已准备的 JVM JSON 依赖，编译生产通知呈现器并用系统服务替身验证不同事件独立保留、重试去重、点击路由及清理边界；不代表 Android 厂商通知分组或真机点击体验已通过。

`cargo run --locked -p bridge-tools --bin test-mobile-urls -- --android-only` 编译并执行 Android URL 与通知页面复用的边界验证；完整双平台入口还需 macOS 的 Swift 工具链。

iOS 通知回归在 macOS 上运行 `cargo run --locked -p bridge-tools --bin test-ios-events`、`cargo run --locked -p bridge-tools --bin test-ios-notification-routing`、`cargo run --locked -p bridge-tools --bin test-ios-notification-source` 和 `cargo run --locked -p bridge-tools --bin test-ios-notification-sources`，并进入现有移动端 CI 作业。分别覆盖真实 HTTP 的多电脑隔离与生命周期、场景与通知点击去重、来源图标文件在提交通知时仍可读，以及按地址选择提醒、在途回调失效和重新开启的基线。后两项的通知系统类型使用替身，系统授权与实际送达仍需 iPhone 验收。

Android 设置页资源合约：`node --test mobile/tests/settings.test.cjs mobile/tests/resources.test.cjs` 检查浅深色资源对齐、文字对比度及两种宿主的配置声明。原生交互另外验收整行与开关点击、后台服务启停、权限返回刷新、设置页主题作用域、主题持久化与跟随系统、提示吐司、翻译、返回原聊天，以及窄屏和大字体布局。

Android 原生电脑选项菜单：`cargo run --locked -p bridge-tools --bin test-android-gateway-menu -- --adb <已有adb路径> --serial emulator-5556 --apk <本轮Test包> --keystore <同签名密钥> --application-id <Test应用标识>`。签名密码由 `CMB_ANDROID_STORE_PASSWORD` 传入。仅对明确可丢弃的模拟器运行，会清空该模拟器中 Test 的偏好、保存合成连接并授予通知权限；拒绝真机序列号。使用生产 Activity/WebView 检查页面颜色、原生主题回退、系统和逐级返回、晚回调取消、导航与生命周期清理、草稿保留以及通知来源偏好。结果位于 `.tmp/android-gateway-menu-tests/`，不等于真机或真实客户端会话验收。

设置页动效另外检查进入和返回、开关与权限布局、主题弹层及浅深色交叉淡化的中间帧；同时覆盖快速反向操作、系统动画时长为零时的直接呈现，以及关闭窗口后的动画和临时画面清理。
