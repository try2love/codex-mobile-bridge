# Agent Note: AI 工具接入只使用当前原生协议

Status: implemented

## Problem

上游同时保留多代手动插件、部分握手字段别名和缺失能力时的降级。旧连接仍能写入时，桌面与网关无法从同一份握手证明实际调用语义。尤其是计划被普通发送替代、会话空闲检查漏读活动目标，均可能改变用户授权的行为。

## Decision

各宿主只接入当前原生协议。宿主从实际握手和运行响应核验协议与能力。网页不能声明协议、进程、账号或权限。旧数据限于现有存档和资料迁移范围。

Codex 控制连接和 stdio 读取 app-server 的 SemVer 标记作为 peer 身份诊断，不按版本高低、稳定版或预发布状态判定协议兼容。只核验当前握手格式、同一连接代次、精确原生进程和目录来源。计划发送必须确认双模式，空闲盘点必须能核验原生目标。原生方法缺失时拒绝该操作。

Codex [原生审批](../architecture/2026-12-17-rust-codex-live-approval-responses.md)按当前 `item/started`、`item/fileChange/patchUpdated` 和对应的 server request 关联内容。文件请求内联的旧 `changes`、命令数组、缺少回合或条目身份的请求都不能授权。线程读取只取元数据，审批上下文按当前 `thread/items/read` 单条查询。审批卡保存操作类型和移动目的地，防止相同差异掩盖目标路径变化。

[原生进程归属](../architecture/2026-12-16-rust-codex-passive-observation.md)通过当前连接的 `server/diagnostics` 对照系统端点或 stdio 子进程。恢复响应需提供[生效的协作模式](../bug-fix/2026-12-29-codex-loaded-thread-subscription.md)、模型设置及匹配的工作目录。旧版缺失字段会使恢复结果保持未确认。

Codex 的已加载状态和直接输入权限由原生服务分别报告。Rust 仅在同一线程的 `thread/read` 明确返回 `canAcceptDirectInput: true` 时允许直接输入。普通发送在解析技能、协作模式前后各检查一次。计划模式、可触发新回合的目标激活、手动建议和异步问题回答也检查该字段。把缺失值等同于允许会使只读线程接受写入。状态、停止与审批按各自的原生依据处理。

Windows 账号事务以当前配置、环境、文件与任务核验服务退出权限，全部选择均在正常退出后写入。它不推断缓存为空、不导出原生凭据，也不使用 `account/read` 的账号类型授权在线登录。[建议归属](../architecture/2026-12-30-current-codex-account-runtime.md)和[只读账号行](../feature/2026-12-19-rust-codex-readonly-account-row.md)分别核对当前用户和工作区。写入仍受[正常排空](../feature/2026-12-28-windows-codex-account-drain.md)约束。

Codex [额度读取](../feature/2026-12-20-rust-tauri-active-codex-quota-snapshot.md)只使用 `rateLimitsByLimitId`。官方保留的 `rateLimits` 单池视图无法区分不同额度池。缺少分组或分组无效时终止本次读取。Hosted 仅允许关闭令牌刷新的账号读取、跳过重置卡明细的额度读取，以及按单个目录查询且 `forceReload=false` 的技能列表。旧字段 `forceRefresh` 即使为假也在派发前拒绝。

Harness Web 直接启动官方 Web 入口，按就绪信息、回环连接归属与认证状态开放页面。启动权限绑定已确认的二进制、脚本、目录与进程。Bridge 插件清单、实例登记与认证端点统一核验协议 1 修订 15。账号目录取自 modelController，历史按 sequenced 投影与 events 游标分页，工作区由默认环境确定主目录。插件来源与已确认的回执用于停机更新，运行条件见[档案绑定](../feature/2026-10-28-dsh-generic-plugin-binding.md)。

Harness 的每次回环请求由 Rust 传输层写入数值 `body.revision = 15`。动作参数不能自行指定修订，目标任务的版本仍取自 `expected.revision`。插件在认证后、订阅或分派前核对修订并拒绝旧的 `identityOnly` 参数。只检查状态读取能减少请求字段，但复用凭据的旧调用方可以跳过状态查询，直接进入采样或写入。握手使用专用 `identity`，读取后继续核对实例、插件和端点代次。

Codex 桌面的[受管 SSH 主机](../architecture/2026-12-17-rust-managed-ssh-host-registry.md)和[原生排队消息](../bug-fix/2026-11-20-native-codex-queue-readback.md)只从当前目录的 SQLite 读取。旧全局 JSON 在桌面升级后可能长期留存。数据库移走、账号切换或主机已撤销时，读取这份副本会恢复已失效的操作目标。存档迁移权限不能作为连接或队列展示的依据。

ZCode 登录只接受 `oauth:browser_session` 的版本 1 记录。官网未指定版本的入口实测仍可能返回拆分键页面。打开登录窗时选用 4.2.0 资源，保存的设备链接仍按原值复核。回跳按官网 `appReturnTo` 顺序重建 `app_version`、`sid`、`mid` 和可选 `name`。授权码留在官网页面。旧键、缺字段、错误版本和未完成的回跳都无法提交凭据。[登录回执](../architecture/2026-12-22-rust-zcode-login-receipt-guard.md)

ZCode 的[官方远控](../architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)用 V4，握手版本为 3。连接前校验完整 hello，只有声明支持驻留历史的服务端才能接收只读请求。独立的会话快照版本为 1。投影校验日志代次、序号、修订、控制状态、队列及待处理交互，缺字段时不能据此认定空闲。请求类型必须与载荷一致，交互和选项标识各自唯一。只投影本次允许和拒绝，屏蔽会改变权限模式的标识、输入改写及持久权限更新。快照投影不向只读 Relay 开放命令。

Antigravity 的工具审批绑定当前回合和连接。等待期间由 CLI 轮询续期，停止、换回合或重连会使旧审批失效。验收在查看详情和响应之间执行一次真实的 Hook 等待查询，逐项检查失效和重复响应。Antigravity 只读取原生分组额度。Hook 入口检查命令所选的事件名、会话和根会话 UUID、来源路径及原生驼峰字段。调用前后必须有 invocationNum 和 initialNumSteps。只有首轮执行的 NO_TOOL_CALL、fullyIdle 为真且 continuationActive 为假时才允许消费普通队列。已经续跑的 Stop 不能再次申请继续。子会话单独核对原路径，根会话编号不能替它获得权限。字段依据见 [Google Hook 协议](https://antigravity.google/docs/hooks)。

Claude Code 以控制握手字段、待处理授权与用户对话队列、进程和任务状态证明可操作会话。SemVer 只作身份记录，不设产品版本下限。所有控制回执只读嵌套的 `response.request_id`。原生目录使用 `value`、`resolvedModel` 和 `displayName`。缺失解析标识的目录无法证明切换目标，停止回执缺失队列信息也无法证明没有后续输入。桌面、远端助手和网关共用[模型目录](../../implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)的核验。

Claude Desktop 使用本仓库文件连接器修订 21。[命令目录](../feature/2026-12-29-rust-claude-skills.md)保留原生可调用标记与内置命令身份。初始请求、重连、暂存确认和业务回执都在签名内绑定修订号。仅同修订且明确声明空闲交接协议 1 的文件连接器可以交接，持有者和在途操作在接替前再次核验。已暂停、同目录或能查到旧会话均不足以证明旧组件能安全释放。列表和详情分别通过 `mobileList`、`mobileDetail` 读取，当前上下文只取 `getContextUsageSummary`。旧版完整上下文调用可能扩大读取范围，逐项读取会丢失同一批次的状态。

[Windows 文件连接](../feature/2026-12-29-windows-claude-desktop-control.md)中，Code 的详情和进度要求原生尾页和锚点分页。Cowork 从自身的记录读取窗口。显式技能查询只接受包含会话编号的选项对象，空参数、裸字符串或附带其他目录的选项无法访问会话目录。

Claude 的模型选择和思考强度由原进程回读。原生自动模式在改用部分模型时会切回默认权限，原执行者此时立即失效。继续使用旧身份可能将后续消息发到用户未选择的权限模式。见 [Claude Code 自动模式](https://code.claude.com/docs/en/agent-sdk/permissions#auto-mode-auto)和[远端助手控制](../feature/2026-12-28-tauri-claude-remote-control.md)。

## Antigravity 当前交互

Windows 已安装的 Antigravity 2.43.1 的 `GetAllCascadeTrajectoriesResponse` 为每个会话返回独立的 `CascadeTrajectorySummary`。根任务与子任务只通过 `trajectoryMetadata.rootConversationId` 和 `parentConversationId` 关联。审批必须来自该会话自己的 `waitingSteps` 与 `requestedInteraction`，回执的 `cascadeId`、`trajectoryId` 和 `stepIndex` 均取自同次读取。已取消中的任务保持忙碌。旧的父级聚合等待列表和 Cascade 归属字段无法证明当前子任务，拒绝据此执行。

原生 `CortexStepRunCommand` 定义了 `proposedCommandLine` 和 `commandLine`。只有当前审批明确指定 `runCommand` 才能投影命令。文件路径、问题及选项来自本次请求的类型化参数，缺失时保持等待。历史步骤内容和推断的选项序号无法证明本次授权目标。Hook 与轨迹摘要使用各自的空闲字段，Hook 的 `fullyIdle` 不能授权摘要写入。

## 回合响应

Codex 按当前原生方法分别核对[启动、追加输入及停止回执](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md#原生回合回执)。桌面、CLI 网关和受管助手在同一个 Rust 会话实现中完成核验。发送后证据不足时保留原请求标识和未知结果。

## 会话写入回执

Codex 0.180.0 的分页历史用 `thread/fork.lastTurnId` 包含分支目标，用 `thread/revert.beforeTurnId` 排除要替换的末轮，再发带 `edit_user_message` 的 `turn/start`。原生跨文件分页会显式返回 `itemsRevision: null`。缺少字段时拒绝编辑，明确为空时必须重新核对输入、回合头和历史链。详见[编辑原始输入](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md#编辑原始输入)。

Codex 0.180.0 的当前导出将删除、归档、启动压缩、改名、设置更新、移动分区和中断的响应定义为空对象。共享会话与新建线程的元数据落盘都按此核对。压缩的回执只确认受理，最终状态由 [turn/completed](https://github.com/openai/codex/blob/main/codex-rs/app-server/src/bespoke_event_handling.rs) 给出。模型设置仍需收到匹配的原生通知，标题及分类仍需重新读取确认。

恢复归档和项目更新会返回原生线程。核对线程标识、provider、工作目录、状态、回合数组及明确的项目归属。清除项目后的原生响应使用空值。若只有空对象、旧式成功标记或其他线程的回执，即便后续列表恰好显示请求值，也无法证明本次写入已获确认。写入后的协议或归属核对失败保留未知结果。见 [Hosted 路由边界](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md#原版侧边栏和归档)。

## 当场审计

[Claude 签名连接](../../implemented/bug-fix/2026-10-16-claude-signed-ready-latency.md)、[会话归属](../../implemented/bug-fix/2026-11-02-claude-session-account-boundary.md)和[回执显示](../../implemented/bug-fix/2026-11-16-claude-receipt-presentation.md)仍约束前台操作、停机及在途写入。本决定取代其中跨修订接替的约定。[上下文](../../implemented/feature/2026-10-14-claude-context-usage.md)继续区分当前摘要与历史请求计数。

[Harness 手动绑定](../feature/2026-10-28-dsh-generic-plugin-binding.md)、[插件分发](../feature/2026-10-29-dsh-mobile-and-plugin-compatibility.md)、[已安装插件识别](../bug-fix/2026-11-12-dsh-shipped-connector-compatibility.md)和[插件来源](../architecture/2026-12-09-dsh-installation-provenance.md)的旧修订运行规则由本决定取代，路径、来源与实例核验仍有效。[原生接入](../feature/2026-11-10-antigravity-native-integration.md)与[停止标记](../feature/2026-11-19-antigravity-native-controls-reviewed.md)保留高水位、来源和权限检查，移除旧字段和终止原因的兼容。[会话控制](../feature/2026-10-14-cli-session-controls.md)、[空闲检查](../architecture/2026-12-21-rust-codex-idle-runtime-observation.md)、[原生额度](../feature/2026-11-21-shared-quota-display.md)和[ZCode 远控](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)各自约束业务及显示。SSH 助手版本、资料迁移和历史游标有各自的数据契约。

## Alternatives considered

以最新上游 SemVer 设最低版本可以减少旧实现探测，但会错误拒绝已经实现同一新协议的构建。只检查产品版本也无法证明握手、清单与实际能力一致。

## Testing

ZCode 协议按[官方源码 82a618d4](https://github.com/zai-org/zcode/tree/82a618d43999f50b22115cfba5d602ec2c6b9e8b/packages/shared/src/zcode-protocol-v4)核对。握手测试通过回环 Relay 验证缺能力时终止当前连接，快照测试单独验证版本冲突、重复交互、权限升级、停止目标与未知运行态。真实官方账号与跨设备连接仍需实测。

Codex 0.180.0 的原生导出与隔离进程同时用于核对[模型目录](../architecture/2026-12-17-rust-codex-native-model-catalog.md)和[技能目录](../feature/2026-12-17-rust-codex-skill-catalog.md)。Claude Desktop 的签名夹具覆盖修订号缺失、相邻修订、混合调用标记和同名内置项，只有当前修订的明确授权可以进入执行阶段。

[运行链切换](../process/2026-12-30-rust-runtime-cutover.md)后重新核对 npm 官方 latest，Codex 0.180.0、Claude Code 2.1.358、Harness 0.4.0-rc.2 与 Windows 本机程序一致。隔离的当前 Codex 原生进程覆盖同 writer、普通入口、生产冷启动、Tauri 连接与审批、解除、EOF 与未知写入。Claude Code 使用隔离用户目录验证账号捕获、中断恢复和拒绝条件。Harness 用原生 WebView2 进行两轮测试。模拟 App 与模型服务只提供协议测试，真实账号与官方 App 操作另验。

Windows 的受影响 Rust 包常规测试及官方 WebView2 专项通过。Debian 通过受影响的 Rust 包测试，并从发行包的 CLI 入口验证 Chromium、WebKit 与真实 Harness 插件。用不同发布版本标记的夹具验证同一握手路径，缺少插件服务时在创建绑定目录前终止。独立插件的测试和本地打包通过，Bridge 内置副本与固定 Git 对象逐字节核验。

官方 npm registry 的 latest 分别为 Codex 0.180.0、Claude Code 2.1.358 与 Harness 0.4.0-rc.2。Harness 的官方 tarball 摘要与 registry 完整性值一致；对已使用服务的 120 份类型声明比较未见变化。实际运行另行验证：Windows 原生 WebView2 专项覆盖 rc.2 鉴权、页面渲染、重复打开及停止；Debian 的当前 Rust CLI 在隔离网络中以 Chromium/WebKit 验证官方 Web、实时连接、注销撤权和控制台停止，随后由真实 rc.2 插件验证投影、权限、模型、Skill、任务、改名、新建及重复请求。当前证据在 `.tmp/harness-rc2/`，类型比较和常量更新不能代替这些运行结果。

Windows 和 Debian 测试覆盖 Codex 版本标记、Claude 初始化、权限改变、错误代次、旧插件拒绝与 ZCode Hello。WSL Debian 和固定主机密钥的回环 SSH 以真实 Claude Code 2.1.358 接入隔离模型服务，核验改名、模型切换及同号重放。Linux CLI 发行包的原版工作台另验 Harness 插件与合成 Antigravity 服务，混合命名、过期事件和缺失计数不能触发自动允许或注入排队消息。Claude Desktop 使用签名文件连接器夹具，官方远控和第三方外壳仍有实机验收缺口。

Antigravity 2.43.1 的摘要与 Hook 专项在 Windows 通过 28 项，Debian 通过 29 项。覆盖旧归属字段、父级聚合审批、缺少当次请求、旧命令字段、正在取消及重复回答。轨迹与审批用隔离服务和原生结构夹具验证，真实账号操作另验。

本机 Windows 的 Claude Desktop 20.3155.1.0 资源中，当前转录处理器同时使用 `toolUseResult` 与 `tool_use_result` 读取工具结果。两者限于程序内部的已保存记录，文件连接器只发送经过筛选的 `toolUseResult`，控制握手和业务回执均要求修订 21。[文件审阅](../architecture/2026-12-09-shared-agent-conversation.md)在 Claude CLI 中按本机记录核验独立的工具调用和成功回执。

## Consequences

同一项操作只需维护一种原生语义，明确的能力缺口可以在派发前发现。缺少当前字段或原生能力的客户端无法完成对应操作。外部程序升级期间必须重新核验，切换失败保留原资料与未确认回执。

Rust 生产请求已移除 schema 外的 `getAuthStatus`，并由源码边界守卫防止直接引用重新引入。Windows 账号切换统一经过显式正常退出和停止态事务，ChatGPT 建议以当前 `account/read` 绑定用户、工作区和默认商业后端；API 登录缺少可靠缓存身份时拒绝独立采样，保留能力缺口。见[当前协议账号事务与建议归属](../architecture/2026-12-30-current-codex-account-runtime.md)及[运行时审计](../process/2026-12-19-python-runtime-residual-audit.md)。静态字面量守卫和定向回归不证明全部动态分派及所有提供方的真实授权均已验收。停止态文件恢复夹具使用当前 CLI 的解析检查，不为既有服务授予缓存证明。
