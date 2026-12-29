# Agent Note: Antigravity 2.38 工具排版与 Swarm 看板渲染修复

Status: implemented

## 问题

1. `bridge/clients/antigravity/model.py` 中 `edit_file` 使用 `Edits`（列表或 JSON 编码字符串）时 `format_tool_call()` 只认 `Target`/`Replacement`，导致只剩文件路径、diff 全丢；`multi_replace_file_content` 对 JSON 字符串编码的 `ReplacementChunks` 同样无法展开；`update_steps`、`update_focus`、`swarm`、`post_message`、`read_board`、`swarm_wait`、`invoke_subagent`、`send_message`、`schedule`、`manage_task`、`ask_question` 等工具直接输出转义 JSON。
2. `web/features/workspace/agents-panel.js` 在 `readTaskDetail()` 使用 `if (detail.entries.length) ... else if (detail.text)` 互斥分支，导致 `swarm:board` 有留言时彻底吞掉 `detail.text` 中的 `plan.json` 目标、分组与成员阵容；列表未渲染 `task.subtitle`；子代理数值毫秒 `entry.timestamp` 未格式化。

## 决策

- `model.py`：解析 `edit_file` 的 `Edits` 与 `multi_replace_file_content` 的 `ReplacementChunks`（兼容列表、JSON 字符串与截断预览），并为 Antigravity 2.38 工具补充可读摘要标题与正文排版（包含 `toolSummary` 通用回退）。
- `agents-panel.js` & `workbench.css`：`readTaskDetail()` 先渲染 `detail.text`（`swarm`/`subagent` 走 Markdown 渲染，`background` 保留纯文本 `<pre>`）再渲染 `detail.entries`；`renderTasks()` 增加 `task.subtitle`；子代理毫秒时间戳按本地时间格式输出。

## 备选方案

也可以仅在前端单独处理 JSON 工具文本，但会污染原生存储步摘要且各端不一致，故工具排版留在 `model.py`、看板互斥分支修复留在 `agents-panel.js`。

截断的 `ReplacementChunks` 数组字符串与 `Edits` 一样保留最多 20 行原始预览，不推断不完整的 diff；完整列表及 JSON 字符串继续展开差异，空列表和空值保持仅显示路径。

## 影响

仅调整 Antigravity 工具展示文案与任务面板 DOM 渲染，不改变后端 API 契约与权限边界。

## 验证

已在独立 PR 分支执行 `scripts/check-boundaries.py`、`test_antigravity*.py`、`test_pr297_safety_regressions.py`、`agents-panel.test.cjs`、`quota-display.test.cjs`、`quota-continuation-ui.test.cjs` 与笔记格式检查。

`test_replacement_chunks_preserve_diff_or_bounded_truncated_preview` 覆盖完整列表、完整 JSON 字符串、截断数组、预览行数限制及空值；截断数组修前只剩路径，修后保留文本且不伪装成已解析差异。

### 2.39 工具与执行记录

采用 windowmmk 在 #328 的工具语义、系统消息过滤、焦点和步骤读取。沿用聊天中的工作状态行，待确认及失效状态优先。文件变更仅使用工具明确成功或能匹配的成功回执，从记录中的替换前后片段生成，不读取当前工作区。新写入缺少创建证据或原文时不计算新增。跨页缺失回执时不推测执行结果。

`tests/test_antigravity_process_and_diff.py` 覆盖失败、拒绝、结果匹配、历史补丁及活动状态。 `tests/desktop-sessions-ui.test.cjs` 检查焦点、进行中步骤和待确认优先级。
