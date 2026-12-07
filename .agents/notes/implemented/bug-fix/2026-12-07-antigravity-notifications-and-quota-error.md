# Agent Note: 修复 Antigravity 额度用尽错误不可见、回合状态误锁及长对话通知卡死

Status: implemented

## 问题

1. **额度用尽步骤未写入本地转录文件**：Antigravity 遇到模型配额用尽（`RESOURCE_EXHAUSTED` / HTTP 429 `Individual quota reached`）时，Language Server 只在内存轨迹尾部追加 `CORTEX_STEP_TYPE_ERROR_MESSAGE` 并递增 `step_count`，并不写入 `transcript.jsonl`，导致 CMB 详情页和通知扫描均完全看不到该错误。
2. **`ERROR_MESSAGE` 与回合中间工具报错的状态反转 Bug**：
   - `ERROR_MESSAGE` 原生带 `status='DONE'`，导致以它结束的回合在 `normalize_steps()` 中维持 `'completed'`，不会触发“需要你处理”异常通知。
   - 反之，回合中途某个工具失败（`ERROR`）之后若后续 `PLANNER_RESPONSE` 恢复并完成回答，原本会永久锁死为 `'failed'`，导致漏发“运行已完成”或误发“需要你处理”。
3. **Antigravity 回合缺少整数字段 `sequence`**：长对话一轮产出超过 40 步消息顶出尾页后，旧的 `anchor` 丢失导致 `notification-attention.json` 永久卡死静音，`notification-completions.json` 的 `running` 列表也持续膨胀。

## 决策

- **规范化回合状态并输出 `sequence`（`bridge/clients/antigravity/model.py`）**：
  - 将 `step_type == 'ERROR_MESSAGE'` 视为 `'failed'` 候选项，并在后续出现成功完成态的 `PLANNER_RESPONSE` 时清除先前的 `'failed'` 标记恢复为 `'completed'`。
  - 将回合起始步骤号 `_startStep` 保留为 `turn['sequence']` 供通知系统使用。
- **仅在存在尾部步数缺口时有界补拉错误步（`cli_session.py`, `store.py`, `adapter.py`）**：
  - 放行只读 RPC `GetCascadeTrajectorySteps`，并在 `waiting_state_by_cid()` 顺带缓存 `stepCount`（不增加额外 RPC）。
  - `AntigravityStore` 在 `read_transcript_page()` 附带内部游标 `_lastStepIndex`；仅当活跃来源的 `expected_steps > _lastStepIndex + 1`（且缺口不超过 32 步）时，通过 `tail_error_steps()` 按 `stepOffset` 轻量化拉取尾部未落盘的 `ERROR_MESSAGE` / 失败 `PLANNER_RESPONSE` 并合并到渲染页（正常无缺口会话零额外开销）。
- **平滑迁移旧通知状态并限制 `running` 积压（`bridge/features/notifications/channels.py`）**：
  - 当检测到携带整数 `sequence` 的桌面会话对应着旧版无 `sequence` 且 `anchor` 已滑出尾页的通知记录时，自动将基线平滑迁移到当前尾页并写入 `sequence`，解除卡死；`running` 未见集合上限收口为最新 64 条。

## 备选方案

曾考虑全量切换为每次读取均调用 `GetCascadeTrajectory`，但长会话 JSON 可达数十 MB（实测近 49 MB），会严重拖慢详情与后台扫描；仅在 `stepCount` 出现尾部缺口时通过 `stepOffset` 拉取尾部错误步（约数 KB），兼顾性能与完整性。

## 影响

- 正常会话零额外开销；配额 429 用尽与工具重试恢复均可准确反映到对话消息与手机/桌面通知。
- 对外通知正文仍严格不泄露原始报错文本或私密标题（遵循既有通知隐私契约），具体配额重置提示在聊天详情错误气泡中展示。

## 验证

已在独立 PR 分支（基于 `try2love/release-v2.2.3-preview.3`）完整跑通：`python3 scripts/check-boundaries.py`、`test_antigravity_notifications_and_quota_error.py` + `test_pr297_safety_regressions.py`（7/7）、`test_antigravity*.py`（248/248）、`test_notification*.py`（88/88）、`test_desktop*.py`（352/352）。

分页仍保持最多260步，轮次身份从完整转录中的原始用户边界继承；分页首步只作为历史游标，不产生新轮次。`test_antigravity_notification_boundaries.py` 覆盖超长单轮、错误送达后追加记录和完成后追加元数据，防止重复提醒。

轮次状态由同一轻量状态折叠规则处理完整转录的页前状态和当前页；明确 DONE 的规划响应才解除之前的失败，CLEARED 与未知状态保留原判断。页前只折叠状态，不生成消息或扩大首屏，避免错误移出分页后被误报完成。

尾部缓存绑定已核验的原生进程身份，RPC 带 expected_identity，回包再次核验进程和现有缓存失效代次后才发布。缓存有效期为2秒，与任务摘要读取节奏一致；步数不变的错误清除也会重新核对，不继续沿用30秒旧错误。代次变化的旧响应直接丢弃，不重放任何写操作。

GetCascadeTrajectorySteps 沿用共享只读 RPC 分派，不进入发送写锁。真实 RPC 调用链夹具在持有发送锁时验证尾部读取仍能进入传输；停止、授权、发送的串行与不重放约束保持。

尾部补读保留错误及必要的原生 USER_INPUT／成功 PLANNER_RESPONSE 状态边界，后两者不伪造正文；恢复或下一轮错误因此不会被错误合并。空转录可用有界原生尾部恢复状态。未知步数、超过32步的缺口不发起无界补读，响应超过32步拒绝发布；这些情况下继续读已有历史，不退回整条大轨迹。

本地组合回归通过真实 DesktopSessions.notification_detail 进入 background 详情：未打开聊天的原生尾部错误仍生成一次 attention；账号、模型刷新、额度和上下文 RPC 均不参与该后台读取。反复扫描和重新加载持久通知账本不重发历史；原生错误文本不进入通知正文。旧状态迁移与恢复 completion 也通过同一路径验证。

可选尾部 RPC 的套接字超时设为2秒、响应上限为1 MiB，收紧原来的8秒默认读取预算；这是单次套接字操作超时，不是整个扫描的绝对截止时间；仍保留最多32步及既有失效检查。超限或旧服务不支持 RPC 时返回已有本地历史，不全量补读，不泄露原生错误正文。新增测试覆盖传输预算和真实 HTTP 404/501 降级路径；原生错误未落盘且补读不可用时仍无法识别该错误，不宣称完全恢复。

旧无序号通知迁移会建立当前页基线，但保留已发现、尚未送达的 pending；分页没有原轮次不等于错误恢复。重复扫描和重启继续使用同一送达键；已送达事件不重发，新轮次或明确恢复仍可撤销过期提醒。回归夹具原先用 fail() 作为状态设置方法，覆盖了 unittest 的断言失败入口，现已改名，并显式关闭通知标题后验证隐私契约。

已观察到运行或新增的轮次在 failed/blocked 后继续保留完成资格。若两次扫描之间直接恢复为 completed，无需额外观察到 inProgress 也能发一次完成通知；历史失败基线、主动中断及已送达键不因此变成新完成。复用现有 running 状态，不增加通知类型或更换送达键。
