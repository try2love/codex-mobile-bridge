# Agent Note: 共享会话呈现与原生语义边界

Status: implemented

## 问题

Codex 已形成可配置的窄宽屏阅读、过程折叠、命令与输出卡片、消息操作、文件审阅和问题卡片。其他接入仍在 `DesktopSessionsView` 重复构造旧式消息与问题表单，导致同一设置的字号、图标、折叠和操作区出现不同表现。原生记录中的 idle、工具完成和整轮完成含义不同，直接套用自动折叠会隐藏尚未确认结束的内容。

## 决策

`turn-presentation.js` 提供公共消息骨架与操作栏，由 `ChatTimeline` 和 `DesktopSessionsView` 共同使用。两者保留自己的正文分页、缓存版本校验、附件授权 URL 和原生操作控制器。共享层只根据已交付的消息和可调用能力呈现，不按 Agent 名称添加功能，不合并不同原生事件的稳定身份。

现有 `chatNodesWithTurnCompletions` 与过程组负责所有接入的响应式排布。以当前会话工作区宽度区分窄屏和宽屏；切换尺寸保留单条展开、命令/输出折叠、换行和滚动位置，父层展开选择按布局保留。其他接入继续使用原始 detail/history fallback，不为统一布局强制更换其读取控制器。切换聊天或接入时清空原会话的组与完成控制器，避免同名行键跨实例复用阅读状态。

公共偏好仍由网关身份归属，同一网关下的各 Agent、直连和云服务复用既有设置；窄宽屏保留各自配置。字号、4/6/8px 阅读间距、6/8/10pt 轮次间距、操作图标、过程最大高度和边界滚动均沿用已接受的组件，不新增平行设置存储。

### 原生证据

[工具等待倒计时与断网用时](../feature/2026-12-23-sleep-countdown.md) 共用过程摘要和前台时钟，各接入独立提供执行时间与结果。

- Claude 的输入与结果仍为独立事件，按 `tool_use_id` 关联真实工具名；明确布尔 `is_error` 才提供工具终态。`compact_boundary` 使用中性的“上下文已压缩”，没有 trigger 证据时不声称自动压缩。CLI 与桌面导出保留已有正文和稳定 ID。
- DSH 的 `tool/call` 与 `tool/result` 保留完整原 JSON；没有关联身份时不猜工具名，也不从正文抽取虚构子 Agent 事件。
- ZCode V4 和保存历史从现有 input/output/error 字段给出分界，保持原单/双换行连接方式。没有可信轮次结束证据时不自动折叠。
- Antigravity 保留原工具文本和 Output 标记，提供展示分界与明确工具名。展示专用的 `completionKnown` 与原通知状态分离。明确 DONE 且无继续工具的最终 Planner 响应才证明成功。截断窗口、缺失状态、继续工具均不证明完成，明确原生错误保留失败事实。

DSH 的调用事件、ZCode 的工具行和 Antigravity 的单个工具调用有明确字符串 `status` 时，将其交给共享的执行详情展示。整轮的 `turnStatus` 决定使用哪个阶段的折叠偏好，不能证明某个具体工具正在运行。没有步骤状态时不按顺序、输出是否为空或工具名称推断。

`activityInputLength/activityOutputOffset` 沿用 Unicode 字符计数，在 Timeline 正文、详情和 sync 缓存前缀一致传递。复制读取经过版本核验的完整正文再按边界切分，不按空行、命令外观或工具名称猜测。独立结果不显示空输入卡。没有分界的旧记录仍可阅读和复制完整内容。

`_history_turns` 不再用 idle 或较早的 `final_answer` 推导成功；明确 `turnCompletionKnown=false` 优先保留未知事实。缺失证据的内容保持可读。共享文件摘要仅在原生 sync body 可按行版本和文件序号读取时打开 `ChatTurnReview`；不存在补丁时不能用当前 Git/workspace 差异冒充。子 Agent 行没有可信详情回调时是状态文字，不是空按钮。任务列表、原生能力和生命周期获取继续由各适配器负责。

共享层在同一轮的历史页拼齐后，按原生调用标识配对编辑和回执，核对来源、路径与成功状态。证据不足、回执截断、同一标识对应多个调用或路径冲突时跳过该项。文件按首次出现排序，重复编辑保留各段内容。公开消息剥离工具入参和内部回执，摘要只给路径与增删数。可以展示已核实的单次编辑，同时保留整轮完成状态未知。

Linux CLI 的 Rust `history_sync` 将已完成回合的[Codex 原生文件审阅](../feature/2026-12-29-rust-codex-recorded-file-review.md)扩展到本机 Claude Code、DeepSeek Harness、Antigravity 和 ZCode 已保存历史。Claude Code 只接受相同调用标识与目标的 `toolUseResult`，逐段检查 `structuredPatch` 的增删数。DeepSeek 采用 `tool/result` 的 `meta.diffs`。Antigravity 采用标记 `DONE` 的完整编辑参数。ZCode 已保存工具状态要求 `completed` 与 `metadata.filediff`。Claude Desktop 文件连接器另按[修订 21](../simplification/2026-12-28-current-ai-protocols.md)核验，受管 Claude 助手只传原有文本和命令行。

本机记录与已验证的编辑前全文相符时，`fileContext=1` 按缺省行的顺序读取，每页至多 20 行和 16,000 个 Unicode 码点。文件序号、题头、补丁和省略行共同决定版本。上下文和补丁只保留在当前有界读取中，路径仅用于显示和比对。旧版本、路径参数、重复调用标识和失败回执均不能取得内容。同一路径出现多次编辑时保留各段记录，只为能核实的单次编辑提供全文。

### 请求卡片

`ChatApprovalUI.question` 共用紧凑下拉框、自由填写区、真正的多选和显式跳过。各控制器继续持有请求 ID、问题 ID、提交去重和决策范围；选项不会在选择时自动提交。`exclusiveWriteIn` 只允许固定选项与自由填写二者之一，其余原生请求允许补充回答；`allowCustom=false` 不增加填写入口，`canSkip/canCancel` 不被视觉复用扩大。

相同请求的刷新复用表单节点，保留焦点、选择和未提交回答；请求或语言变化按同一 provider/session/request 作用域恢复仍有效的字段。失效连接的卡片不因保存了草稿而重新获得写入权限。

### 操作图标与复用资产

用户审核的 37 个操作图标统一保存在 `web/shared/process-icons.js`，使用 24×24 画布、1.6 描边、圆端点和 `currentColor`。图标随正文字号缩放，与标签垂直居中；状态、展开箭头和子 Agent 的稳定几何身份保持独立。未知工具改用开口明确、握柄圆润的扳手；待批准权限使用盾牌钥匙孔，避免对勾造成已批准的错觉。

`scripts/export-process-icons.cjs` 从唯一源导出 `assets/process-icons/` 的 37 个独立 SVG 与总览图，`--check` 验证导出一致。资产与接入逻辑分成独立本地提交，项目主页可直接复用 SVG，无需复制聊天代码或使用系统图标字体。运行与验证截图仍只放 `.tmp/`。

`activity-icons.js` 优先使用原生明确的 `activityType` 和条目种类，再匹配提供方的真实 `toolName`。Codex `commandActions` 只保留原生 type 判别字段；全部动作一致且可识别时才使用读取、目录或搜索图标，混合与未知动作仍显示终端。文件的 add/delete/update/move_path 可区分新增、删除、编辑和移动，混合变更保持文件汇总；不解析补丁或命令正文推测类型。

DSH 0.2.2-rc.5 本机安装包的原始工具定义确认其小写名称，ZCode 4.2.0 的原生工具元数据确认 Read、Write、Edit、Glob、Grep、Bash、Agent、TodoRead、TodoWrite、Skill；其保存记录只读名称另确认 AskUserQuestion。映射按提供方隔离，不把 Claude 的同名工具目录套用到其他接入。定义存在不证明当前会话已经启用能力。未知 MCP 工具使用插头，其他未知工具使用扳手，不凭显示文案猜分类。

关联结果沿用真实工具身份；没有关联工具名的输出使用独立输出图标。Write 可能覆写已有文件，不能仅凭名称显示新增。搜索返回图片不改变原搜索图标。`activityType/commandActions` 贯通 Timeline、sync index/process/body 与 Web 保存缓存；仅工具名或操作元数据变化也会使原版本失效。此元数据只影响呈现，不改变正文、稳定 ID、请求作用域或写入权限。

## 备选方案

复制 Codex 样式到每个接入改动局部，但会继续维护多套过程与审批表单，后续字号、图标和折叠修复容易漏接入，因此抽出当前真实共用组件。

让所有 Agent 直接实例化 `ChatTimeline` 能减少控制器数量，但会连带改变 native detail/history、权限、轮次和重连读取契约，本次不采用。仅收拢呈现，保留已有读取与写入链路。

从工具名称或助理正文推断补丁、子 Agent 和完成状态能提供更多按钮，但无法证明原生能力与身份。本次只映射实际字段，未知内容保留普通活动，不增加推测性协议。

## 验证

原生语义测试覆盖 Unicode、空行、原文不变、独立结果、缓存前缀、截断历史窗口、明确错误与继续工具。浏览器用生产 Web 组件和隔离响应覆盖四类接入，以及 Codex 原有交互回归；测量图标对齐和字号，检查尺寸变化、请求焦点、草稿、原生补丁与未知完成状态。运行数据和截图仅保留在 `.tmp/shared-agent-conversation-20261209/`，不提交。

图标扩展的回归覆盖原生文件动作、关联结果、元数据独立刷新、离线缓存、工具名提供方隔离、37 图导出一致性，以及 Chrome/WebKit 的窄宽屏、14/20/26px 字号、浅深色和实际组件。证据位于 `.tmp/process-icon-system-20261209/`；原生包只读核对与合成会话回归分开记录，不能据此宣称所有上游工具都已端到端执行。

## 影响

新接入可以复用相同消息和请求呈现，但仍需提供真实原生语义与经过核验的操作能力。本次没有新增框架、配置格式或原生启动方式，不替换执行 owner，不放宽账号、签名和工作目录权限。浏览器合成结果不等于所有 Agent 的真实上游任务、手机真机或跨平台原生执行已验收。

## 相关笔记审计

- [按接入实例复用外壳](2026-11-02-shared-client-shell.md)：部分重叠，继续保留接入 ID、导航与账号隔离，本篇扩展会话呈现。
- [Codex 窄宽屏过程与当轮审阅](../feature/2026-12-08-codex-responsive-turn-review.md)：部分重叠，保留其视觉与阅读契约，公共组件扩展到其他接入。
- [恢复逐条中间过程展示](../simplification/2026-11-19-unfold-native-chat-process.md)：其旧外层排布由后续已接受的响应式方案替代；原文保留历史取舍与只读、作用域、正文分页边界。
- 原生启动兼容、DSH 升级来源和跨地址样式同步的既有决定不受此次呈现抽取改变，不合并这些笔记。
