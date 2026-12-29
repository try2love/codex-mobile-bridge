# Agent Note: AI 工具接入只使用当前原生协议

Status: implemented

## Problem

上游同时保留多代手动插件、部分握手字段别名和缺失能力时的降级。旧连接仍能写入时，桌面与网关无法从同一份握手证明实际调用语义。尤其是计划被普通发送替代、会话空闲检查漏读活动目标，均可能改变用户授权的行为。

## Decision

各宿主只接入当前原生协议。版本检查和能力证明由宿主执行，网页不能声明协议、进程、账号或权限。旧数据限于现有存档和资料迁移范围。

Codex 控制连接和 stdio 统一核对 app-server 返回的首个版本标记。当前稳定版基线为 0.180.0。Windows App 内置的 0.180.0-alpha.5.1 使用同一组实验协议定义，其他预发布标记无法证明这项一致性。计划发送必须确认双模式，空闲盘点必须能核验原生目标。原生方法缺失时拒绝该操作。

[原生进程归属](../architecture/2026-12-16-rust-codex-passive-observation.md)通过当前连接的 `server/diagnostics` 对照系统端点或 stdio 子进程。恢复响应需提供[生效的协作模式](../bug-fix/2026-12-29-codex-loaded-thread-subscription.md)、模型设置及匹配的工作目录。旧版缺失字段会使恢复结果保持未确认。

Codex 的已加载状态和直接输入权限由原生服务分别报告。Rust 仅在同一线程的 `thread/read` 明确返回 `canAcceptDirectInput: true` 时允许直接输入。普通发送在解析技能、协作模式前后各检查一次。计划模式、可触发新回合的目标激活、手动建议和异步问题回答也检查该字段。把缺失值等同于允许会使只读线程接受写入。状态、停止与审批按各自的原生依据处理。

Harness 核心采用 0.4.0-rc.1。官方 Web 启动前核对可执行程序的版本输出，手动插件加载时核对实际核心。清单、登记与认证端点的协议 1 修订 13 必须一致。账号目录取自 modelController，历史按 sequenced 投影与 events 游标分页，工作区由默认环境确定主目录。插件来源与已确认的回执用于停机更新，运行条件见[档案绑定](../feature/2026-10-28-dsh-generic-plugin-binding.md)。

ZCode 官方远控地址使用 v4，握手按官方 protocolVersion 3 校验，连接代次与会话请求同时核对。

Antigravity 只读取原生分组额度。Hook 入口检查命令所选的事件名、会话和根会话 UUID、来源路径及原生驼峰字段。调用前后必须有 invocationNum 和 initialNumSteps。只有首轮执行的 NO_TOOL_CALL、fullyIdle 为真且 continuationActive 为假时才允许消费普通队列。已经续跑的 Stop 不能再次申请继续。子会话单独核对原路径，根会话编号不能替它获得权限。字段依据见 [Google Hook 协议](https://antigravity.google/docs/hooks)。

Claude Code 以 2.1.358 的控制响应为基线。初始化核对版本、待处理授权、用户对话、进程与任务，所有控制回执只读嵌套的 `response.request_id`。原生目录使用 `value`、`resolvedModel` 和 `displayName`。缺失解析标识的旧目录无法证明切换目标，停止回执缺失队列信息也无法证明没有后续输入。桌面、远端助手和网关共用[模型目录](../../implemented/feature/2026-12-20-rust-tauri-claude-model-catalog.md)的核验。

Claude Desktop 使用本仓库文件连接器修订 20。初始请求、重连、暂存确认和业务回执都在签名内绑定修订号。仅同修订且明确声明空闲交接协议 1 的文件连接器可以交接，持有者和在途操作在接替前再次核验。已暂停、同目录或能查到旧会话均不足以证明旧组件能安全释放。列表和详情分别通过 `mobileList`、`mobileDetail` 读取，当前上下文只取 `getContextUsageSummary`。旧版完整上下文调用可能扩大读取范围，逐项读取会丢失同一批次的状态。

[Windows 文件连接](../feature/2026-12-29-windows-claude-desktop-control.md)中，Code 的详情和进度要求原生尾页和锚点分页。Cowork 从自身的记录读取窗口。显式技能查询只接受包含会话编号的选项对象，空参数、裸字符串或附带其他目录的选项无法访问会话目录。

Claude 的模型选择和思考强度由原进程回读。原生自动模式在改用部分模型时会切回默认权限，原执行者此时立即失效。继续使用旧身份可能将后续消息发到用户未选择的权限模式。见 [Claude Code 自动模式](https://code.claude.com/docs/en/agent-sdk/permissions#auto-mode-auto)和[远端助手控制](../feature/2026-12-28-tauri-claude-remote-control.md)。

## 当场审计

[Claude 签名连接](../../implemented/bug-fix/2026-10-16-claude-signed-ready-latency.md)、[会话归属](../../implemented/bug-fix/2026-11-02-claude-session-account-boundary.md)和[回执显示](../../implemented/bug-fix/2026-11-16-claude-receipt-presentation.md)仍约束前台操作、停机及在途写入。本决定取代其中跨修订接替的约定。[上下文](../../implemented/feature/2026-10-14-claude-context-usage.md)继续区分当前摘要与历史请求计数。

[Harness 手动绑定](../feature/2026-10-28-dsh-generic-plugin-binding.md)、[插件分发](../feature/2026-10-29-dsh-mobile-and-plugin-compatibility.md)、[已安装插件识别](../bug-fix/2026-11-12-dsh-shipped-connector-compatibility.md)和[插件来源](../architecture/2026-12-09-dsh-installation-provenance.md)的旧修订运行规则由本决定取代，路径、来源与实例核验仍有效。[原生接入](../feature/2026-11-10-antigravity-native-integration.md)与[停止标记](../feature/2026-11-19-antigravity-native-controls-reviewed.md)保留高水位、来源和权限检查，移除旧字段和终止原因的兼容。[会话控制](../feature/2026-10-14-cli-session-controls.md)、[空闲检查](../architecture/2026-12-21-rust-codex-idle-runtime-observation.md)、[原生额度](../feature/2026-11-21-shared-quota-display.md)和[ZCode 远控](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)各自约束业务及显示。SSH 助手版本、资料迁移和历史游标有各自的数据契约。

## Alternatives considered

保留已签发插件的多版白名单可减少重新部署次数，但会继续维护不同的控制面。按产品版本号代替协议检查实现简单，却无法识别清单、实际端点与当前能力不一致的情况。

## Testing

Windows 和 Debian 测试覆盖 Codex 版本标记、Claude 初始化、权限改变、错误代次、旧插件拒绝与 ZCode Hello。WSL Debian 和固定主机密钥的回环 SSH 以真实 Claude Code 2.1.358 接入隔离模型服务，核验改名、模型切换及同号重放。Linux CLI 发行包的原版工作台另验 Harness 插件与合成 Antigravity 服务，混合命名、过期事件和缺失计数不能触发自动允许或注入排队消息。Claude Desktop 使用签名文件连接器夹具，官方远控和第三方外壳仍有实机验收缺口。

## Consequences

同一项操作只需维护一种原生语义，明确的能力缺口可以在派发前发现。代价是旧版工具和手动插件需要先升级。外部程序升级期间必须重新核验，切换失败保留原资料与未确认回执。
