# Agent Note: Claude 模型错误事件、终态判定与失败消息重试

Status: implemented

## 问题

Claude Desktop 在模型不存在、限流或连接失败时会写入带 `isApiErrorMessage` 的 assistant 事件，但原来的转写解析把它当成普通助手消息，手机只显示一条普通回复，回合也不会进入失败终态。即使解析出错误行，Desktop 文件连接器在 `sanitize('getTranscript')` 中又会丢掉 `isApiErrorMessage` 和 `error`，导致真实 Desktop 路径拿不到错误元数据。

失败消息需要支持重试，但旧实现把原消息正文写回输入框并立即保存草稿、调用普通提交：会覆盖用户正在输入的下一条草稿、消耗当前附件和引用，而且只拿到历史行里的截断预览。历史刷新重建行对象后，旧错误节点闭包仍引用旧对象，`indexOf` 找不到就把搜索范围放大到整段对话，可能把更晚的用户提示当成失败消息重发。

## 决策

Claude Desktop 文件连接器在 `sanitize('getTranscript')` 保留 API 错误行的 `isApiErrorMessage: true` 与 `error` 字符串（最多 200 字符），不携带原生行里的其他私有字段。`bridge/clients/claude/model.py` 把带该标记的事件转成 `role/kind = 'error'` 的行，正文取文本块，缺失时回落到 `error` 字段或默认文案；行上显式写入 `turnStatus: 'failed'` 与 `turnCompletionKnown: true`，把 API 错误事件本身作为终态证据。

`DesktopSessions._history_turns` 不再对任意 `role='error'` 行无条件写入失败终态，而是先采纳消息自带的 `turnStatus` / `turnCompletionKnown`。因此 Antigravity 明确报告 `turnStatus='inProgress'`、`turnCompletionKnown=false` 的错误行不会被覆盖。会话级 `error` 兜底只用于没有消息级权威终态、会话未断开（`connected` 不是 false）、状态不是 active、且最后回合没有助手正文的情况；断线错误不能证明回合已经结束。

API 错误行的失败终态只是兜底：同一回合里后续出现成功的根 `result` 时，模型解析把该回合此前挂起的错误行改为 `turnStatus='completed'`、`turnCompletionKnown=true`，错误卡片仍保留显示，但历史同步不再把已经恢复的回合发布为失败。后续根结果失败或缺失时维持失败兜底；新的用户提示会清空上一回合的挂起错误行。

连接器清洗契约改变后 `CONNECTOR_REVISION` 从 16 升到 17，旧注入闭包不能直接跟随新 owner generation，必须重新注入才能继续连接，避免旧闭包继续丢掉 `isApiErrorMessage`。

错误卡片的重试/切换模型按钮取决于 `freshDetail`、`canMutate()`、`busy` 和 `capabilities.send/models`。这些状态进入 `renderMessages()` 的节点缓存 stamp，且 `updateComposer()` 发现错误卡片动作资格变化时会重建消息节点，发送回执后按钮不会继续缺失。

历史同步的指纹和 `syncControl` 包含 `session.error`，`sync.watch` 也把 `error` 纳入版本摘要，错误状态变化会触发客户端刷新。

前端错误卡片的重试直接发送，不修改实时输入框、草稿、附件、引用或 Skill 选择。重试先从当前 `lastMessages` 按稳定 `key`/`id` 找到错误行，再只在该行所属 `turnId` 内向前查找原始用户消息；找不到目标或该回合没有用户消息时不发送。若原消息被截断，先通过 `syncMessageText()` 读取经过版本校验的完整正文，失败则不发送截断文本。发送使用独立 `mutate('send', {text, mode: 'send'}, ...)`，只把重试内容作为临时发送预览，不调用 `saveDraft()` 或清空实时草稿。

## 验证

`tests/claude-connector.test.cjs` 验证文件连接器保留 `isApiErrorMessage`/`error` 且不泄露同一原生行中的私有字段。`tests/test_claude_turns.py` 验证连接器清洗后的错误事件形状能解析成错误行并带失败终态、会话错误在无助手正文时标记失败，以及带 `turnStatus='inProgress'` 的错误行不被覆盖。`tests/test_shared_agent_semantics.py` 的既有断线错误用例继续通过：会话断开时错误行和 `session.error` 都不证明回合完成。`tests/desktop-sessions-ui.test.cjs` 验证重试读取完整正文、保留实时草稿和引用、按稳定 id 找到被复用的错误节点、不会越过失败回合重发更早或更晚的用户消息，以及 `busy` 清除后错误卡片按钮恢复显示。`tests/test_claude_turns.py` 覆盖后续成功根结果把 API 错误兜底改为 completed、失败结果保持 failed。

测试使用模拟 Desktop 事件和前端夹具，没有连接真实 Claude Desktop 触发模型不可用错误；未在真机验证错误卡片的视觉样式与触控布局，也未覆盖重试消息附带原消息附件的情况（重试目前只重发正文）。

## 备选方案

只在管理器的 `role='error'` 分支把终态改成 failed：实现少，但会覆盖 Antigravity 等适配器已经给出的 `inProgress` 权威状态，也会把断线提示误当成回合完成；把终态证据放到 Claude 错误行自身，由统一循环采纳，其他接入显式状态保持不变。

连接器直接透传整条错误事件：能保留最多字段，但会把原生行里的私有信息带到手机；只保留布尔标记与有长度上限的错误码，解析需要的元数据仍完整。

重试把原文写回输入框再调用 `submit()`：复用提交逻辑，但会覆盖并落盘用户正在写的草稿，也会消费当前附件和引用；独立构造重试请求并直接 `mutate('send')`，不触碰实时草稿。

重试直接使用历史行里的 `text`：实现简单，但长提示只有 6000 字节预览，会静默丢掉后续指令；先经 `syncMessageText()` 读取完整且版本匹配的正文，读取失败就不发送。

错误节点闭包直接调用旧 `message` 对象或全对话搜索前一条用户消息：刷新重建对象后容易定位失败；按稳定 id 解析当前行并限制在同一 `turnId`，找不到就停下。

## 影响

Claude API 错误现在以独立错误卡片显示，回合标记为失败且完成状态已知；其他适配器显式给出的非终态不再被错误行覆盖，断线状态仍保持未知。错误状态变化进入同步版本，客户端会刷新。重试不会改动用户正在编辑的草稿、引用、附件或 Skill 选择，但只重发原消息正文，不重发原消息附件；完整正文读取失败时不会退回截断预览。

## 记录审计

- [共享会话呈现与原生语义边界](2026-12-09-shared-agent-conversation.md)：本篇补充 Claude API 错误事件的终态证据和失败重试交互，不改变其工具身份、截断窗口和 Antigravity 明确错误保留规则。
