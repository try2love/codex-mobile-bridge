# Agent Note: WebUI 契约对齐、离线重连修复、Hook 队列界面与死码清理

Status: implemented

## 问题

1. `OfflineChatReader.capture()` 对非 Codex 客户端读取 `timeline.rows.get(...)` 与不存在的 `timeline.syncProcesses`，导致离线重连同步抛出 `TypeError`。
2. `web/shared/updates.js` 在单主题触发 HTTP `400` / WS `1008` 后全局锁死或切入错误状态，连带阻断同页所有正常订阅。
3. Antigravity 后端虽已暴露 `queued` / `queue-action`，前端未接线且弹出「由原生客户端管理」的错误提示，造成卡住的队列项无法在 WebUI 编辑、切换或取消；并发 `stop-task` 被 `this.busy` 静默拦截；截断消息的 `editMessage` / `revert` 未拉取完整正文；Cloud Web `/d/<uuid>` 路径被下载资格正则拦截；Desktop Gateway 面板忽略仅修改思考强度；`create` 吞掉未确认标题告警；默认模型会话隐藏额度入口；`agents-panel` 未支持 `?id=` 详情展开；存在 `CreationModelPicker` 误导文案、漏译英文 i18n 与死 DOM/CSS。

## 决策

- 修复 `OfflineChatReader.capture()`，按 Codex (`rows.get`) 与桌面端 (`sync.rows` / `sync.processes`) 分流读取，彻底清除 `syncProcesses`。
- 在 `updates.js` 引入基于二分的 `rejectedSpecs` 单主题隔离，在多主题订阅遇 HTTP `400` / WS `1008` 时仅回调失败主题自身 `failed` 并立即重连其余健康主题。
- 为 Antigravity 接通 `desktop-queue` 消息管理目标（通过 `queue-action` 实现队列模式切换 `queue <-> steer`、退回草稿 `edit`、取消 `cancel` 与内联提示条），其余桌面客户端保留原生提示；允许 `stop-task` 绕过发送忙锁；补齐全文本拉取、Cloud Web 36 位 UUID 下载识别、思考强度变化判定、`quotaAvailable` 入口显示、有界任务详情抽屉及 i18n / 死选择器清理。
- 严格保留作者既定设计：不恢复前景 60 秒额度自动轮询定时器（同步修正 `docs/quota-display.md` 过时措辞，与 `2026-11-30-gateway-update-subscriptions.md` 保持一致），并保留 `CreationModelPicker.valid()` 对 `cache.identity` 的强制核验。

## 验证

在独立 PR 分支执行全部 150 份可运行 Web / Mobile Node 测试及 `test_web_assets.py` / `test_resource_layout.py`；不含可选 `node_modules` 或 Node 22+ 专属的 21 份测试文件未在本机执行。

## 备选方案

本轮集成保留本 PR 的主体方案，没有重新选择平台或接入路线；缓存、Hook 和队列恢复的实际备选与取舍见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。

## 影响

队列编辑增加独立持久记录，断线和页面切换后仍可恢复；存储不可用时不删除原队列项。 后续修正与验证范围见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。
