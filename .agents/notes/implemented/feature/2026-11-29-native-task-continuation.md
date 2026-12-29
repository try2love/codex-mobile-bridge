# Agent Note: 明确点击后用原生空轮次继续中断任务

Status: implemented

## 问题

Codex 原 App 可以在没有输入内容时把主动作变为继续任务。Bridge 空草稿只禁用发送，用户只能另发一条“继续”。普通文字会产生额外用户输入，不能代替已核验的原生继续协议。网络断开、瞬时服务错误与额度、认证错误也不能凭文案混为同一恢复条件。

## 决策

已连接 Codex 会话的最新轮次符合原生条件且没有待处理请求、Goal 或在途提交时，空输入区的主动作显示“继续任务”。有文字、引用或附件时保持既有发送动作；点击继续只提交操作 ID 和原轮次 ID，不清除输入、附件、引用或所选 Skill，也不修改工作模式选择。离线、断开、正在运行、待批准或缺少已核验能力时不开放此动作。

服务用 `continue-task` 专用 POST 校验操作形状，再复用 `send()` 的原连接、action lock、CLI 账号与释放准入、持久提交账本和 `_dispatch()`。继续项以可选 `resumeTurnId` 绑定原生轮次；派发前再次核对同一轮次仍可继续。请求使用 `input: []`、`turnTrigger: resume_interrupted_task`，沿用当前原生 collaborationMode 与继承线程设置，保持 owner/provider/auth/cwd。没有新建 writer、发送替代提示词、自动重连、定时继续或写入重放。

提交账本之后、实际分派之前再次核对当前连接和原轮次，拒绝入账期间已观察到的变化。CLI／Hosted 原生适配器必须收到原 `resumeTurnId`，再使用不带历史消息的 `thread/read` 和 `thread/turns/list(limit=1, itemsView=notLoaded)` 取得当前运行状态与最新轮次 header；目标 ID、终态资格及此时的审批／缓存状态同时通过才派发。内部目标字段只到达 CLI 或本机 Hosted 私有适配器，不进入原生 `turn/start` 参数；旧 Desktop IPC 原有请求形状不变。不支持这类有界读取的运行时拒绝继续，不回退到全量历史或另一 writer。

这是写前的实时证据核验，不是原生原子 compare-and-swap。原生读取完成之后到写入之间仍可能发生外部状态变化；该最后窗口由原生运行时的忙碌／状态校验与既有未知回执语义处理，不能宣称完全消除所有并发变化。

操作先以 unknown 入既有账本，再请求原生运行时。相同 ID 返回原回执；另一 ID 仍指向已尝试的同一轮次时也返回既有回执，不重复执行。客户端在同一网关、主机、会话、provider、账号和原轮次下保留操作 ID。原生拒绝或连接断开不把 unknown 推断为未执行；在途普通消息或排队消息也阻止新继续。后续新轮次独立判断。

分页时间线不含完整轮次数组。网关在同一份快照中给出继续能力和对应的原轮次 ID，存在在途提交时同时收回两者。手机优先使用该 ID，旧网关返回完整历史时沿用末轮 ID。缺少依据时提示刷新。SSH 原生适配器同样需要这个内部目标做写前核验，切回旧 IPC 时移除该字段。

## 原生证据与范围

核验对象是本机原 App `26.1120.50957`，build `30866`，bundle ID `com.openai.codex`；以下是该版本的静态代码证据，不作为 App 版本白名单。

- `webview/assets/async/993845.87872ed7a7.js` 的 composer 经 `VvpR.R9` 调用 manager `startEmptyTurn()`，携带 `turnTrigger: resume_interrupted_task` 与当前 collaborationMode。
- `.vite/build/app-server-host.js` 的 `startEmptyTurn()` 以 `continuationInput ?? []` 构造输入，经既有 `executeTurnStart()` 发起 `turn/start`，原生 busy 检查不把活跃任务当作待继续任务。
- 同一 composer 的 `tYeY` 模块允许 interrupted；failed 仅允许 `serverOverloaded`、`policyCapacityUnavailable`、`internalServerError`，以及 `httpConnectionFailed`、`responseStreamConnectionFailed`、`responseStreamDisconnected`、`responseTooManyFailedAttempts` 对象分支。`other` 只匹配原生的暂时不可用／请求过多模式，并排除 usage、quota、rate limit、billing 和 credit 词语。

共享纯投影遵循这些条件，不根据任意额度或网络文案发明可继续状态。若原生把额度中断表示为 interrupted，仍按该明确状态允许继续；其他额度错误沿原 App 的既有处理。非 Codex Agent 未核验同等原生能力，继续隐藏此动作；WSL 自有适配器也未因共享 UI 自动获得新权限。

原 App 的 renderer 还会取得 writing-block follow-up context；Bridge 沿用既有线程继承与原生协议，不读取或注入 renderer 内存。本轮静态证据与合成夹具不证明全部 renderer 附加上下文或真实账号恢复条件都已验收。

## 既有记录核对

[额度自动继续](2026-11-21-quota-continuation-and-mobile-rings.md)部分重叠，但它有独立、默认关闭的额度监控授权与 fresh 门禁；本改动不修改其后台逻辑或扩大其范围。[输入区定制工具栏](2026-11-14-custom-composer-toolbars.md)继续决定布局与发送偏好；本改动只增加当前原生状态驱动的主动作。没有活跃 proposed/rejected 记录覆盖本次原生空轮次继续契约。

## 备选方案

- 复用普通发送并填入“继续”最容易接入既有 UI 和账本，但改变了用户输入，且没有使用原生空轮次语义，因此不采用。
- 单独实现继续 writer 能使普通 `send()` 保持不变，却会重复并容易遗漏 CLI 账号、释放准入、提交锁和未知回执规则；复用现有分派链只需增加原生继续标识。
- 为所有 failed 状态开放按钮能覆盖更多错误，却违背已核验原生错误分类，尤其会把额度或认证问题当成瞬时故障，因此保留明确能力边界。

## 影响

手机与 Web 在符合原生条件时可以明确继续任务，普通草稿与附件保留。代价是每次继续在既有账本增加一个小记录；未知回执可能需要用户核对并处理，不能保证自动从空轮次的历史恢复确认。相同原轮次的未知操作不会因为换 ID、刷新、重新打开页面或忽略展示记录而重新执行。

## 验证

`test_native_continue.py` 先复现缺少服务入口与适配器丢弃原生 trigger，修正后覆盖生产 IPC 分派、Hosted 原生 RPC、CLI active 门禁、空输入与原模式、同 ID／同轮次去重、持久 unknown、普通在途提交、错误分类、原生状态变化、登录与 CSRF。`native-continue.test.cjs` 的10项检查实际执行共享动作推导和生产提交函数，覆盖双击、未知回执重开、草稿、附件、引用、离线及不支持状态。

独立审阅进一步复现了缓存仍是旧 interrupted，而原生已完成或中断新轮次时的误继续，以及 `_save_ledger()` 期间原轮次变化后仍然分派的问题。新增回归先红，再验证旧／新 completed、interrupted、active、header 读取期间的审批、缺少原目标元数据及正确同轮次；CLI 与 Hosted 均不再向错误目标写入。另行检查旧 Desktop IPC 不携带内部字段、Hosted 私有传输保留目标字段，而且原生 RPC 不出现该字段。

Chrome 与 WebKit 宽窄视口的4项浏览器检查实际点击生产 composer 主按钮，验证只发 ID／turnId，以及请求在途期间新输入的草稿在 unknown 返回后保留。首次运行因未安装默认 Chromium 与沙箱内 WebKit 启动失败未执行页面，改用已有 Chrome channel 并在隔离配置下运行后四项通过；未下载浏览器或使用用户 profile。真实原 App、手机设备及付费模型继续行为需单独验收。
