# Agent Note: Claude 工具回执与最终回答展示归类

Status: implemented

## 问题

真实 Claude 历史中工具回执可带附加 text，原投影把 text 显示为普通 user，导致回执打断过程分组。助手原生 stop_reason 也被连接器过滤，中间工具说明与最终回答无法区分。

## 决策

连接器仅增加 sourceToolAssistantUUID 和已知 stop_reason 的安全白名单。原生 user 事件同时具有工具来源与 tool_result 块时，其 text 标记 interaction=response，仍保留原 role。普通补充不按正文推断。助手 end_turn 文本为最终回答，tool_use 文本为中间说明；其他结束原因不猜测。

[PR #347](https://github.com/try2love/codex-mobile-bridge/pull/347) 的 API 失败按错误行展示。连接器只透传布尔标记，空闲交接须遵循[当前 AI 协议](../simplification/2026-12-28-current-ai-protocols.md)的同修订检查。共享历史只用已知回合末尾显式失败的错误行补足未知状态，当前回合还须为空闲且无等待中的提问。活动任务、嵌套失败、普通诊断、后续有效回复及单独的会话报错均不适用。通知继续要求原生 result。错误不生成重发操作，不替换输入框或历史模型、用量。

## 备选方案

- 所有带 tool_result 的事件都视为互动回复：来源不足，保留工具来源字段作为附加证据。
- 根据“批准”等字词折叠：会误伤用户补充，拒绝。

## 影响

改动只作用于共享展示元数据，待审批请求和原生响应接口不变。不扩展凭据或其他原始事件字段的导出范围。

## 验证

当前分支通过本地与 SSH 合成记录、连接器字段过滤、跨修订交接拒绝、活动与待确认状态、浏览器宽窄屏失败提示和草稿保留验证。未注入真实 Claude Desktop。

真实本地事件结构只读核验；回归覆盖混合工具回执、普通补充、stop_reason 以及连接器白名单。当前 Test 中 Claude 接入关闭，不能据此宣称已完成新任务的实时交互验收。
