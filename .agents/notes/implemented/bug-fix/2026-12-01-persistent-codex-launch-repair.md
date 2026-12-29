# Agent Note: macOS 已初始化 Codex 的普通启动登记独立修复

Status: implemented

运行中的旧组件与下次启动登记分开核验。详见[接入组件更新](../architecture/2026-12-28-client-component-updates.md)。

后续[启动环境自修复与实际加载核验](2026-12-09-codex-gui-environment-registration.md)补充 LaunchAgent 在当前 GUI 域的即时加载、每 30 秒的无网关环境恢复，以及当前 App 是否实际加载接入的身份与端点核验；本篇保留独立登记修复、状态分离和更新保护的决策及现场证据。

## 问题

手机网页反复提示“尚未连接原桌面会话”，重建连接不能给已经启动的 stdio 执行器补装适配器。已调查的本机现场已有共享配置与完成回执，但没有普通启动记录、GUI 分派器、当前 GUI 环境变量或登录登记任务；原 App 直接启动包内 CLI，旧 IPC socket 也没有监听者。网关已有普通启动 helper，自动准备却停在“无法确认 Codex 桌面任务状态”。最初为什么缺少登记没有历史证据，不能断定从未登记还是后来被清理。

原 `Accounts._initialize_desktop_runtime()` 只有核验到共享连接或完成正常重启后才调用 `enable_ordinary_launch()`。当连接与登记同时缺失，当前任务未知会同时挡住重启和下次启动登记的修复。登记错误只存在于 `preparation.ordinaryLaunchError`，当前连接准备成功仍会掩盖下次普通启动的失败。

## 决策

维护范围覆盖 macOS、Linux 和 Windows 本机 Codex 的已初始化接入。复用现有分派器、登录登记、初始化锁和 30 秒维护循环，将未来启动登记从当前运行连接的任务审计中拆开。原 App 继续持有唯一 writer，原账号、provider、cwd 和会话归属保持原有契约。已登记网关的握手暂不可用时，若运行锁仍被占用或不能确认进程已退出，维护循环等待恢复。登记完成后同一轮直接复用结果。

### 独立维护登记

`repair_ordinary_launch()` 只在已有私有配置、`preparation.state=complete`、所选 App 与 CLI 的规范路径仍匹配时运行。它在账号操作 gate 和桌面任务审计之前取得原初始化锁，再核对配置和完成回执，调用现有幂等 `enable_ordinary_launch()`。客户端管理器只为启用的接入调度，关闭或取消会在入口、锁内、读取 GUI 环境后及发布登记前核对。

LaunchAgent 如何在 Bridge 未运行时维护 GUI 环境，以及如何区分未来启动登记和当前进程实际加载，见[后续启动环境修复记录](2026-12-09-codex-gui-environment-registration.md)。

持久的解除接管状态在维护入口、共享初始化锁内和普通登记锁内继续生效；维护不能重置 `takeover.enabled=false`。原环境的记录与比较恢复、官方 Node 的签名核验及监督进程祖先边沿用[原生工具与持久解除接管](2026-11-29-codex-native-tool-launch-compatibility.md)，不会退回旧启动链。

该步骤不调用 configure、connect、stop、start 或会话写入。首次配置仍走原初始化事务；缺失、损坏和 pending 回执不能被独立维护改为完成。第三方 `CODEX_CLI_PATH` 与登录项继续保留并报告冲突。损坏 JSON 的容器类型转换为可报告的核验失败，避免维护线程因属性访问异常退出。

配置和准备回执的读取错误在初始化锁内记录到同一私有诊断文件，原始文件保持不变。不存在配置时直接返回，不为尚未初始化的 home 创建运行记录；目录或诊断文件身份不可核验时仍拒绝写入。

正常的实时连接检查、任务未知保护和首次准备事务继续运行。当前未加载适配器的 App 仍需一次正常重启才能使用修复后的登记；这项维护本身不为它重启，也不承诺启动环境能改造正在运行的进程。

### 连接与登记分别报告

`desktopRuntime.launchRegistration` 单独描述未来启动登记检查的 ready、failed、waiting 或 unchecked；现有 preparation 描述当前连接准备。后续增加的 `desktopRuntime.currentLaunch` 单独描述当前进程接入状态，只有私有活动记录、进程身份与端点核验一致时才报告 loaded；已有的登记 ready 回执不能证明当前进程已加载适配器。Web 与 Desktop 共用账号页面分别显示当前连接可用但登记失败、正在核验以及下次启动生效。旧后端的 `preparation.ordinaryLaunchError` 仍能显示。

私有 `ordinary-launch-status.json` 保存版本、home、核验时间、当前结果及最近一次错误，不保存凭据或聊天。同一稳定结果最多每五分钟写一次；变化立即写入。重新创建账号管理器只读取诊断历史并返回 unchecked，磁盘上曾经 ready 不能证明本次 GUI 环境仍有效。登记记录或写盘失败不丢弃已经验证的当前连接，也不触发第二次重启。

解除接管立即清除内存中的登记结果。状态读取先核验持久停用状态，发现本实例或另一网关已解除接管时返回空的 `launchRegistration`，不从旧回执恢复 ready。Web 与 Desktop 在 `disabled=true` 时隐藏并清空登记文案，保留用户明确重新启用原生连接的入口。

### 更新保护

后续的[独立运行时副本](../architecture/2026-12-04-codex-adapter-bundle-retention.md)为新启动适配器解除安装目录耦合；本节占用预检仍保护从旧安装目录启动的进程，首次过渡需要正常退出重开。

macOS 更新预检按目标冻结网关的规范路径枚举同用户进程，通过系统 argv 保留路径中的空格，并在读取前后核验 image、uid/ruid、进程代次和退出状态。目标进程的实际角色是 `codex-desktop-runtime` 时拒绝更新，提示结束任务并正常退出 Codex；没有任何退出信号。进程已退出可继续，身份变化或读取失败则暂停更新。原生参数读取保留 errno，以区分枚举后的正常退出与无法核验。

预检复用更新准备、应用替换前的既有调用点。分派器仍按摘要保存在不可变目录；本次没有增加运行时安装布局或旧版本回收器。限制升级直到适配器自然退出，避免原位替换它仍会读取的冻结归档。当前故障没有证据归因于升级，该保护补齐普通启动长期运行时的交付边界。

## 2026-12-08 现场复核

本次只读调查复核已安装的 `2.2.3-preview.3`，没有执行初始化、解除接管、应用重启、安装或配置迁移。原 Codex 的应用包路径为 `/Applications/ChatGPT.app`，其包标识仍为 `com.openai.codex`；显示名称不能代替进程身份。以下时间均为北京时间。

- 当前 App 于 20:23:51 启动，官方启动日志在 20:23:56 记录主执行器直接使用包内 `CodexCLI.app/Contents/MacOS/codex`，未经过 Bridge 分派器。原 App、utility host 和主 CLI 的启动环境快照均没有 `CODEX_CLI_PATH`；共享目录也没有活动接入记录。官方握手成功只证明桌面自身可用，不能证明 Bridge 已加载。
- Bridge 桌面进程于 22:26:44 启动，当前服务进程于 22:33:55 启动。既有本地管理通道返回 `configured=true`、`disabled=false`、`launchRegistration.state=ready`，但 `nativeConnected=false`，准备状态为 `waiting`，原因为“无法确认 Codex 桌面任务状态”，并带 `taskStateUnavailable=true`。当前 GUI 环境、普通启动记录和登录项都存在，不能把这次故障解释为从未初始化。
- 22:32 至 22:49 的六次重连均返回 HTTP 409；其中四次耗时约 20 秒，两次很快拒绝。源码中的 `activate()` 会尝试在原 App 打开聊天并等待连接，失败后设置重建建议；这条路径不会为运行中的 stdio 执行器补装适配器。`prepare_desktop_runtime()` 的登记维护可以成功，同时 `_initialize_desktop_runtime()` 仍被任务未知保护挡住，两者并不矛盾。
- GUI 环境中的登记在调查时已经就绪。登录任务已运行一次并以 0 退出；系统启动时间为 12 月 4 日，不能直接归因于当天系统重启。现有记录没有保存 20:23 启动前的 GUI 环境变化，尚不能确定是哪个操作清除了覆盖、哪次启动未继承覆盖，或是否存在其他启动时序影响。需要在普通图标启动、登录恢复和更新重启各入口分别保留脱敏的启动核验，不能用晚于 App 启动的 ready 回执倒推当时已经生效。

另有一个独立的可复现缺陷：12 月 7 日 20:43、22:53，以及 12 月 8 日 08:03、10:04、14:17，系统保存的接入进程崩溃栈均包含 `_enter_buffered_busy`、`Buffered_close` 和 `SIGABRT`。这些 PID 对应 App 主进程发起的辅助启动探测；后续 utility 发起的主会话仍成功握手，不能把辅助崩溃直接认定为本次主连接丢失的原因。

生产 `_passthrough()` 在 daemon 线程中调用 `sys.stdin.buffer.read1()`。隔离调用该函数，让合成子执行器读完第一条输入后正常退出，同时保持上游 stdin 打开，可以复现解释器退出时无法取得输入缓冲锁：期望退出码 0，实际为 `-6`，错误为 `Fatal Python error: _enter_buffered_busy`。复现使用本机 Python 3.15.2；现场冻结进程的崩溃栈来自 Python 3.14，二者证据层次分别保留。主接入 `desktop_host.serve()` 已使用不持有 CPython 缓冲锁的 `os.read()`，辅助透传分支尚未沿用这一约束。

脱敏现场快照、选定日志摘录、崩溃摘要和隔离复现保存在仓库私有 `.tmp/initialization-investigation-20261208/`，不提交凭据、控制令牌或聊天数据。本次仅补充调查事实，没有修复上述辅助退出缺陷，也没有完成普通退出重开、登录恢复和更新重启的实机验收。当前会话的恢复仍须在任务结束后走既有正常退出与重新启动流程；未来修复需要分别证明登记有效、当前进程确实加载接入，以及辅助探测正常退出。

## 备选方案

- **只再做一次初始化。** 现有事务可以恢复当前连接，成本最小；但缺失登记仍会被任务未知挡住，不能解决下次普通启动反复失联。
- **失联时直接重启 Codex。** 自动化程度最高，也容易加载适配器；但未知任务可能仍在执行，原生 owner 不能安全迁移，因此保留实时任务保护。
- **独立常驻执行器。** 能让运行时独立于 GUI；但改变会话 owner、动态工具与审批归属，需要另行设计与验证，不适合登记缺失的修复。
- **改写 App 安装包或所有启动入口。** 可以直接约束参数，却增加签名、升级及启动习惯成本；现有用户 GUI 分派器已具备所需能力。
- **把所有网关运行时迁入新的不可变安装目录。** 可以允许适配器运行时升级；但需要新的安装、回滚和安全清理协议。本次选择复用占用预检，代价是更新前需要正常退出 Codex。
- **仅隐藏解除后的登记提示。** 页面改动较少，但后端仍可能向其他消费者返回过期 ready；因此同时清除内存状态并以持久停用状态约束读取，页面再处理旧后端或迟到结果。

## 验证

- 后端定向回归共 166 项通过，覆盖独立登记、未知任务、账号 gate、pending/损坏回执、匹配身份、互斥、取消、第三方覆盖、错误持久化、当前连接保留、更新预检及资源/模块边界。新增测试先复现缺失登记不能修复和错误不可见，再随实现通过。
- 后端共同回归运行账号、任务空闲、客户端生命周期、共享运行时、hosted 接入、Windows/Linux 普通启动与 Windows 更新预检，共 300 项，1 项按平台跳过。工作树路径超出 macOS Unix socket 限长；仅将 `test_codex_desktop_runtime.ROOT` 指向 `/private/tmp` 隔离夹具根复验，没有修改产品行为或测试断言。
- Node 运行账号、客户端生命周期/连接、操作翻译与更新控制器，共 289 项通过。生产资源加载器下的 Chromium/WebKit 宽窄视口回归共 4 项通过，验证双端展示且零写请求。
- 笔记格式检查（329 篇）和归档封印检查（无归档记录）通过，`git diff --check` 通过。笔记树检查仅报告已有 `2026-11-12-chat-media-playback.md` 的“本机路径”示例死链；用未改动 HEAD 的笔记树复验得到同一失败，本次没有新增失效引用。
- macOS 原生 argv 检查只使用测试创建的 Python 子进程，验证空格保留和目标角色阻止更新；它不代表已执行真实安装包升级。
- 与本地持久解除接管及原生监督链集成后，新增或收紧的用例先复现解除后的 ready 残留、配置/准备记录的早期错误未持久化，再验证修复。登记与账号回归 81 项、原生监督进程与解除回归 11 项、双端账号 UI 80 项通过。独立回环夹具中的 Chrome 通道与 WebKit 宽窄视口共 4 项通过，覆盖登记错误、下次启动提示及解除后隐藏旧 ready；页面没有业务写请求。首次浏览器运行因缺少项目 Chromium 和沙箱下 WebKit 启动失败未进入断言，后续使用已安装 Chrome 及宿主环境中的现有 WebKit 完成验证；没有下载运行时或操作真实 Codex。笔记格式 393 篇、归档 2 篇通过；笔记树仍只报告既有“本机路径”示例链接。

## 影响

已经完成初始化的接入可以在无活动通道、任务未知或账号操作等待时补齐未来启动登记，减少重复初始化的诱因。当前连接与持久登记失败可以分别排查，网关重启后仍保留上次错误。代价是一个私有诊断回执、周期性的登记核验，以及运行中适配器阻止网关应用内更新。

本次仅交付源码和 PR，没有修改真实启动登记、重启真实 Codex、构建安装或部署。安装后的普通退出重开、注销重登/系统重启、GUI 自动恢复与登录登记的先后顺序、真实升级/回滚和 Codex 更新布局仍需单独验收。现有隔离浏览器与子进程结果不证明这些场景已完成，也不承诺未来任意 Codex 版本永久兼容。

## 历史笔记核对

检索普通启动登记、LaunchAgents、冻结归档覆盖的 proposed、implemented、rejected 记录。v2.2.3-preview.1 合并时，本地同日的持久接入提案由本篇接管；其原始方案与现场记录保存在合并基线。独立登记、状态分离、任务保护、不可原位覆盖以及真实退出重开、登录顺序、升级的未验收边界均保留。后续安装验收须包括至少两次普通退出重开和一次注销重登或系统重启；本轮源码合并没有执行这些操作。

- [普通 GUI 启动](../feature/2026-11-22-codex-ordinary-launch.md)：部分取代仅在连接成功后维护登记的时机，互链保留原分派器、身份、用户环境及历史隔离验收边界。
- [原生连接恢复](2026-11-21-desktop-connection-recovery.md)：部分重叠，沿用维护调度与冻结归档不得原位覆盖的教训。
- [共享初始化](../feature/2026-11-22-codex-shared-initialization.md)与[启动准备](../feature/2026-11-12-native-runtime-startup-preparation.md)：部分重叠，保留首次接入、pending 回执和未知任务保护，增加独立诊断。
- [共享运行时数据边界](../architecture/2026-11-08-codex-shared-runtime-data-deletion.md)：部分重叠，保留唯一 writer 和原生数据边界。
- [发布安装包升级](../testing/2026-11-18-published-package-upgrade.md)：部分重叠，占用预检不替代原发布和实机验收流程。
- [Windows/Linux 普通启动](../feature/2026-11-22-codex-windows-linux-ordinary-launch.md)：平台范围不同，登记方式保持原有实现。
- 其余命中与本决定无关，保留原篇：`2026-11-14-desktop-stream-v13`（快照）、`2026-10-29-dsh-mobile-and-plugin-compatibility`（DSH 插件）、`2026-11-11-windows-initial-wsl-inventory`（WSL）、`2026-11-12-windows-native-side-chat-writer`（Windows 管道）、`2026-11-10-macos-update-accessibility-attribution`（辅助功能归属）、`2026-10-28-wsl-timeline-lock-order`（WSL 锁序）、`2026-11-10-windows-update-zcode-holder-preflight`（ZCode 占用）、`2026-11-11-cli-explicit-force`（CLI 强制恢复）、`2026-11-04-zcode-connection-choice-and-api`（ZCode 连接）、`2026-11-11-linux-codex-lifecycle-worker`（Linux 生命周期）。
