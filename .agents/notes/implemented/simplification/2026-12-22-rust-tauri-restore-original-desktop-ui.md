# Agent Note: Tauri 复用现有桌面界面

Status: implemented

## Problem

迁移期间把 Rust-only Codex、Claude、WSL、客户端扫描和 ZCode 操作卡片加进共享桌面页面，导致 Tauri 预览偏离用户现有界面。用户明确要求 Tauri 复用原前端，而不是继续重写或扩展一套迁移专属页面。

## Decision

Windows x64 的[Claude 连接](../feature/2026-12-29-windows-claude-desktop-control.md)沿用客户端页启用开关与原版准备窗口。已安装的默认项可选择，启用和显式初始化分别执行，扫描始终被动。下文初期只读清单中的 Claude 行已由这一规则取代。

desktop/ 与 web/ 继续作为唯一可见界面来源，撤回迁移期新增卡片/表单/页面和专属 UI。HTML、CSS 与其余前端资源保持原版；仅保留必要的运行模式适配：renderer.js 禁用 Tauri 不支持的 Gateway 启停、端口修改和工作台跳转，widgets.js 在 Gateway 不存在时给原设备卡提供空状态，desktop-sessions.js 将原版 ZCode 连接动作转交 Rust。原版页面结构、导航、卡片、文案与样式不改，不增加任何迁移提示或替代控件。Tauri 仍由 rust/desktop/adapter.js 提供 API 兼容层。

原版客户端管理页内已有 ZCode 官方远控面板继续使用原布局；Tauri adapter 将其旧 `desktopSessions(zcode-official-*)` actions 映射到 typed Rust 登录、连接、断开和 Forget actions。连接确认后直接调用 Rust Relay，不再走 Gateway 客户端切换；旧凭据迁移和外部手动 callback 明确 fail closed。原版面板还复用已有折叠行展示[当前连接可见的会话与分页文字](../architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)，读请求随当前连接失效。

原版客户端页的旧 `desktopSessions` `status` / `list` / `scan` 请求在 Rust 返回稳定的 no-Gateway status 与空库存，而非未实现错误；客户端启停/扫描 Gateway client 的写操作仍 fail closed。这个空库存是桌面不再持有 Gateway 的事实，不伪造用户客户端连接状态。

`list` / `clients` / read-only `scan` 现在进一步投影 Windows 安全安装清单中的 Codex、Claude Desktop、DeepSeek Harness 和 ZCode 已安装行，保持原版表格/管理入口可见；行统一为 disabled、disconnected、non-selectable，Codex 标记本机历史只读，Claude/DeepSeek 标记 Rust 写接入尚未迁移，ZCode 可打开既有官方远控管理面板。安装清单只扫可信标准安装路径，不读取进程、账号、凭据或历史；Gateway client setup/enable 仍拒绝。

允许修改前端适配与 Tauri 窗口配置来复用原界面，不要求相关实现与 Electron 完全相同；验收重点是用户可见 UI 与原桌面版一致。主窗口初始尺寸和最小尺寸对齐 Electron 默认值（1100×850，最小 820×640），语言切换时原生窗口标题与原页面标题保持一致；这些可见行为均由回归测试锁定。

Rust 后端和本机命令能力不随 UI 回滚删除。原版概览账号与额度卡继续使用既有 `accounts(list/details)` 页面契约：Rust 只投影当前 Codex 身份，额度详情仅接受匹配的活动 ChatGPT 只读 ID，quota action 复核身份并使用 Codex 只读额度接口，5 分钟内存缓存按活动身份和模型键失效；没有新增账号或 quota 控件。原版项目主页、设置说明与帮助链接使用固定目标白名单；任何任意 URL 和 Gateway-only 目标均拒绝。未接入旧页面契约的其它 Rust 功能不能宣称为桌面 UI 已迁移。rust/desktop/build.rs 每次构建前清理生成目录，避免已撤回的旧卡片资源继续留在 Tauri 包内。

## Quota continuation compatibility

原始配额恢复设置保持原有 DOM、文案和样式。Rust 桌面模式不提供自动继续服务，因此复选框保持禁用，且不触发读取或轮询旧 accounts 动作；这避免了将不支持的请求错误展示为红色消息。该功能没有被伪实现，也没有迁移其任务与持久化状态。

## 文件传输设置

原版高级面板的文件传输字段组在 `cli-only` 下使用原生禁用状态。揭示面板和窗口聚焦都跳过旧 Gateway 请求，防止本机桌面尝试保存另一服务的阈值。文件传输策略由 Linux CLI 网关的[原版工作台](../feature/2026-11-30-bounded-directory-upload-policy.md)读取和修改。

## Tauri 账号只读动作

Rust 账号快照返回 `readOnlySnapshot:true` 时，原版账号面板在发送请求前禁用和拦截账号切换、导入、编辑、删除、扫描、管理模式、提醒与更新写操作。详情读取另由 `readOnlyDetails` 白名单声明：Tauri 当前投影 `models` 与 `usage`，Linux Gateway 未声明详情能力，因此不触发额度自动查询，并禁用模型与额度读取按钮。没有接线的旧动作不会进入 handler，也不会在原版账号页生成错误提示。该能力字段只约束请求，不替换页面结构或增加新控件。

## Alternatives considered

- 保留 Rust 专用卡片继续逐项替换原 UI：拒绝，继续改变用户已要求复用的桌面界面。
- 新建独立的 Tauri 页面或再做视觉重写：拒绝，不符合复用原前端的目标。

## Consequences

原版页面布局和现有入口保留；只禁用 Tauri 不支持的 Gateway 专用动作。Rust 适配层继续保留，尚未迁移到旧 window.bridgeDesktop 契约的功能没有新造可见入口。后续优先补 API 兼容，不再新增页面。

## Verification

最初复用原版页面时，旧 Electron 安装归档已做只读比较：.local/windows-preview/20261216-175502-320/previous-installation/resources/app.asar 内 67 个 desktop/ 文件全部能与当前源文件对应；16 个 HTML/CSS/图像/字体静态文件 SHA-256 全部相同。差异仅为三个为 Tauri cli-only 模式保留行为的 JS 文件：desktop/features/clients/desktop-sessions.js、desktop/features/overview/widgets.js 与 desktop/shell/renderer.js。归档 desktop/index.html 与当前源页面 SHA-256 均为 b94dbe81615569a1d8d5d5dbe8c7948c52d8a8c78c8a040f87de4cd95680ff78。

原版 HTML/CSS 由同一构建流程打包，各功能的行为适配以后续模块决策和当前工作树为准。原版 Electron 窗口默认值为 1100×850、最小 820×640；Tauri 配置同步并由 `tests/rust-tauri-original-ui.test.cjs` 锁定。
`cargo test --locked --offline -p bridge-desktop`：106 项通过；`cargo clippy --locked --offline --all-targets -p bridge-desktop -- -D warnings`：无告警。
`node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs`：124/124 通过，含原生窗口标题/尺寸与原版 ZCode 面板旧契约桥接回归。Tauri Gateway-only action guard 不启动服务；ZCode connect 绕过 Gateway client toggle；旧手动 callback/凭据迁移 fail closed。构建后的嵌入资源与原页面比对：53 个白名单 JS/CSS/字体/图像资源 SHA-256 全部一致，HTML 仅包含预期 CSP 与 bridge 注入，没有迁移专属提示或卡片。
完整 `npm run test:desktop` 执行 196 个测试文件、2,451 项用例；2,438 通过、10 项跳过、3 项失败。三项均在未修改的 `tests/timeline-pagination.test.cjs`（`refreshMeta` 方法缺失及两项空页游标推进），单文件复跑同样失败；本轮改动文件与 timeline suite 无关，未延伸修复。
- WSL ext4 `bridge-cli`：8 项 CLI 单测与 4 项交互生命周期测试通过；`bridge-codex`：134 项通过、1 项 ignored，包含 CC Switch/Magpie 合成配置契约。真实 Windows Codex `profile_snapshot` 只读探测未产出快照，故 CC Switch/Magpie 的真实 Tauri owner/账号联调仍未验收。
Windows Rust 预览已原位替换到产品版本 2.2.3/helper 0.1.1；事务 `.local/windows-preview/20261223-080117-217/record.json` 状态为 `installed`，ZIP SHA-256 `493be9ae3df4191d5eae0e76c6c3a327078cb750e930b132d05488c98ae98315`，安装 EXE SHA-256 `59ed886e481f2157294fbbf4d77b7f1930786caa682459aa5fb09ddec8beb5fb`，helper SHA-256 `2c53bff7b1133d2b3cc9d49e1afd10bb46776fb8524f8b176fcd9063e52386d4`。正常关闭旧 Bridge 后安装并启动 PID `46492`；窗口句柄非零、标题“Codex 手机网关”、`Responding=True`，该进程无 TCP listener，6 个后代均为 WebView2、没有 Python 子进程。实机 AX/screenshot 核验显示原版概览及客户端表格；Claude/DeepSeek 不可用状态使用通用文案，账号页保留原版配额区且禁用复选框、无错误。没有新增 SSH UI，没有 Rust/Tauri 迁移提示；没有进行旧版截图逐像素对比。独立旧版 Gateway PID `6744` 未停止或连接。主窗由 `desktop/index.html` 生成，仅注入 CSP 与 adapter。

本轮 `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/quota-continuation-ui.test.cjs`：133/133 通过；运行态 fixture 验证 Tauri 保留原版额度设置结构、禁用未迁移的自动继续且不发出旧 API 请求，client row 不出现 Rust/Tauri 迁移文案。`npm run verify-notes`：628 篇通过；`git diff --check` 通过。

安装运行进程树另经只读核验：6 个后代进程均为 WebView2 组件，没有 Python 子进程；独立旧 Gateway 不属于 Rust 桌面进程树。

本轮 Rust workspace `cargo test --locked --offline --workspace`：647 项通过、3 项忽略、26 个测试套件；workspace strict Clippy 无告警；Rust 依赖边界检查通过（13 packages）。

WSL ext4 上运行 `cargo-linux.sh test --locked --offline -p bridge-cli`：CLI 单测 8/8、交互 PTY 生命周期 4/4 通过；覆盖控制台正常退出、Ctrl+C、终端挂断后服务保持运行，以及稍后从 Ratatui 界面经显式确认停止服务。

实机 UI 核验覆盖三个原版界面：概览保持原导航/卡片且没有迁移提示；客户端页保留原表格与操作列，状态文案为通用“暂不可用”而不提 Rust/Tauri；账号页原版额度控件仍呈现、禁用且无红色错误。该核验为可见结构/状态，不是与旧安装截图的逐像素比较。

Tauri 与 Gateway 账号 UI 回归由 `node --test tests/accounts-ui.test.cjs tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/quota-continuation-ui.test.cjs` 覆盖，217/217 项通过；Tauri 允许白名单模型/额度详情，Gateway 只允许身份列表并阻止未支持的详情请求。

2026-12-23 账号页 `readOnlySnapshot` 前端门禁已进入 Windows x64 Rust 预览。包版本 2.2.3、helper 版本 0.1.1，事务 `.local/windows-preview/20261223-111210-149/record.json` 状态为 `installed`；ZIP SHA-256 为 `0984a76d880bf8c89ae1d2a56e40494004fcc06c1231f0ff65a40e032a81819e`，安装 EXE SHA-256 为 `23c9891abb94f54a0b463525bbd3166676b99088eac9453bb1df319280b863b3`。事务内 6 个文件摘要均与安装目录核对一致。PID 9588 的窗口标题为“Codex 手机网关”，`Responding=True`；进程树有 7 个 WebView2 子进程，没有 Python 子进程或 TCP listener。关闭请求等待 15 秒未结束后，按用户预先授权，只终止了路径核验为该 Bridge EXE 的 PID；没有操作 Codex、Magpie 或 CC Switch。`node --test tests/accounts-ui.test.cjs tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/quota-continuation-ui.test.cjs` 为 216/216 通过。Windows 原生桌面自动化工具在两次 `list_apps` 调用及重置后的重试中均返回 `codex app-server exited before returning response 1`，本轮没有截图级 UI 验收。

随后加入 `readOnlyDetails` 白名单，并以包版本 2.2.3/helper 0.1.1 重新原位安装。事务 `.local/windows-preview/20261223-120808-908/record.json` 状态为 `installed`，ZIP SHA-256 为 `b6cd80236831d07fd650cf7b615f418f32f8ad21f73834306e9f93fe4ff870b3`。新进程 PID `28492` 窗口响应正常，6 个 WebView2 子进程均为预期组件，没有 Python 子进程或 TCP listener。Windows `bridge-desktop` 单测 116 项、workspace strict Clippy、Linux WSL `bridge-desktop` 112 项与 `bridge-gateway` 106+2 项均通过；前端账号/桌面/配额回归 217/217 通过。

## Related

- [Tauri 本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [Rust + Tauri 重构提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
- [移除桌面 Gateway 提示](2026-12-21-rust-tauri-remove-desktop-service-notice.md)
- [受管 SSH helper 与 typed 写操作边界](../architecture/2026-12-21-tauri-managed-ssh-helper.md)
