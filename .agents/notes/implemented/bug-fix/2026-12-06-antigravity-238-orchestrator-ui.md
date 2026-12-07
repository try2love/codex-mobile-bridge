# Agent Note: Antigravity 模型弹窗与新建选择器的 Orchestrator 分组渲染与 60s 缓存自动刷新

Status: implemented

## 问题

1. 前端模型弹窗与新建会话模型选择器仅把模型列表渲染为扁平单层列表，无法区分 Antigravity 2.38 两层 `Orchestrator`（规划模型 + 执行模型）与普通模型。
2. 当外层模型选项容器继承 `:is(#model-dialog,.ds-model-dialog) .model-options` 的 `grid-auto-rows: 42px` 时，嵌套分组区块必须具备更高或匹配的权重，否则整个分组块会被压缩到 `42px` 行高造成选项重叠。
3. 打开 Antigravity 模型弹窗若命中超过 60s 的本地模型目录缓存，界面不会主动在后台核对刷新，导致上游模型/额度变化不能及时同步。

## 决策

- **模型设置弹窗分组与样式修复（`web/features/clients/desktop-sessions.js`, `web/features/clients/desktop-sessions.css`, `web/shared/i18n.js`）**：
  - 将 `orchestrator === true` 的条目归入 `Orchestrator`（`规划 + 执行`）分栏显示（使用 `plannerName` 作为简短标签，保持单选与额度徽章对齐），并同步更新隐藏 `<select>` 的 `<optgroup label="Orchestrator">`。
  - 在 `desktop-sessions.css` 使用 `:is(#model-dialog,.ds-model-dialog) .model-options.is-grouped`（权重 `(1,2,0)` 覆盖 `presentation-controls.css` 的 `(1,1,0)`）切换为 `flex-direction: column` 与 `>*{flex:none}`，并同步匹配 `@media(max-height:700px)` 规则。
- **Antigravity 60s 过期缓存后台自动刷新**：打开模型弹窗时，若 `updatedAt >= 60s`（或缺失），立即先展示缓存列表并保留用户已编辑选择（`edited`），同时在后台发起 `refresh=true` 核对更新；非 Antigravity 客户端行为保持不变。
- **新建聊天选择器分组（`web/shared/creation-model-picker.js`）**：存在 `orchestrator === true` 条目时使用 `<optgroup label="Orchestrator">` 分组展示，无该标记的后端保持原有扁平 `<option>` 列表。

## 备选方案

曾考虑只改模型名称前缀而不做分组渲染，但列表较长时难以一眼区分“直接执行模型”与“Orchestrator（规划 + 执行）”。本方案在无 `orchestrator: true` 时完全退化为原有扁平渲染，无副作用。

## 影响

- 仅涉及前端展示层与静态资源，无后端文件交集，与 `#304`–`#306` 及核心性能 PR 零冲突，可独立合并。
- 无 `orchestrator: true` 的客户端与既有 `CreationModelPicker` 契约完全不变。

## 验证

已执行 `python3 scripts/check-boundaries.py`、前端 Node 测试（`antigravity-model-picker.test.cjs`、`desktop-sessions-ui.test.cjs`、`quota-display.test.cjs`、`quota-continuation-ui.test.cjs`、`session-list-cache.test.cjs`、`localization.test.cjs`、`layouts.test.cjs`、`frontend-assets.test.cjs` 共 313 项，含无头 Chromium 桌面 `1280x800` 与手机 `390x664` 实测布局零重叠验收）及 note 校验脚本。

分组仅接受 `orchestrator === true`，其余值均按普通目录项展示。聊天设置和新建聊天保留所有合法模型 ID，不根据模型名字、原生版本号或未知标记删项；合成旧版平铺目录仍能解析原始 native model。

后台刷新保留已经编辑的选择；所选模型或思考强度从新目录消失时，禁止应用并要求重新选择；思考强度全部失效时仍保留该区域和原因提示，重选后清除提示，不静默回落到当前模型或默认强度。请求代次、账号身份、会话与弹窗存活检查继续约束迟到响应；刷新失败保留同账号已有目录。

模型和思考强度单选项重绘时，仅在原控件确实持有焦点且该选项仍存在时恢复焦点，避免方向键只能切换一次或后台刷新打断键盘操作。`tests/browser/model-catalog.spec.cjs` 在真实 DOM 检查明暗与宽窄布局、长名称、键盘焦点、过期缓存先画、刷新失败保留和切号迟到响应关闭。
