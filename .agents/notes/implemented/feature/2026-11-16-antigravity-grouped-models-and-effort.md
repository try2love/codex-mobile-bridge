# Agent Note: Antigravity 模型列表按基座聚合与思考强度选择

Status: implemented

## 问题

Antigravity 原生 `GetUserStatus` 的 `clientModelConfigs` 会把同一个基座模型的多种思考强度拆成扁平条目（例如 `(Low)`、`(Medium)`、`(High)`、`(XHigh)` 共十余项），直接平铺会让模型弹窗与配额列表冗长重复，且原生面板原有 `effort: False` 限制让用户无法复用共享的「思考强度」分段控件。

## 决策

- **基座模型与变体聚合**使用启用条目的原生分组与强度后缀。旧客户端继续识别原有标签，新后缀在分组的 `defaultThinkingSuffix`、模型 ID 后缀及标签一致时也可聚合。只有基座 ID 不与独立模型碰撞、每种强度唯一对应原生模型时，才生成有序的 `efforts`、`defaultEffort` 与 `variants`，并按基座去重配额。缺少证据的括号名称保留为独立选项。
- **强度校验与原生枚举还原**：新增 `canonicalize_model_selection()` 与 `_resolve_from_catalog()`，将 `(model, effort)` 还原为原生 `MODEL_*` 枚举供 `StartCascade` 与 `SendUserCascadeMessage` 使用；对需要强度但缺省、强度不被该模型支持、或手动填写 `MODEL_*` 同时传 `effort` 的请求显式报错。
- **向后兼容与动态能力暴露**：`resolve_model_display()` 与 `_save_session_model()` 将历史已保存的扁平变体 ID（如 `gemini-4-hydrogen-xhigh`）自动投影为 `(base_id, effort, modelDisplayName)`；`Antigravity` 与 `DesktopSessions` 仅在目录实际包含带 `efforts` 的分组模型时开放 `capabilities.effort`（保持 `manualEffort: False`），新建弹窗同步启用 `fallbackCapabilities.effort: true`。

同名、同强度但原生 ID 不同的条目保留扁平选择，不按目录顺序覆盖任一模型；该基座其他强度也保持扁平，使每个原生 ID 仍可明确选取。

## 备选方案

曾考虑在前端单方面用正则折叠展示而不改后端契约，但这会导致配额重复、各端（桌面/Web/管理页/新建会话）显示与发送逻辑分裂且无法持久化标准 `(model, effort)`；集中在 Antigravity adapter/cli 层统一聚合与映射可让共享模型弹窗直接生效并保持旧配置兼容。

## 验证

`test_antigravity_model_collisions.py` 用新声明的强度验证原生枚举与默认值，覆盖相似的 Preview 标签、缺少分组声明时的原始 ID 选择以及重名冲突。

- 基于 `upstream/main` (`1004e5ae`) 独立分支实测：
  - `python3 -B scripts/check-boundaries.py` 通过；
  - `python3 -B scripts/test-backend.py --source-only -p "test_antigravity*.py"`：`113/113` 通过；
  - `TZ=Asia/Macau node --test tests/desktop-sessions-ui.test.cjs tests/frontend-assets.test.cjs tests/client-accounts-ui.test.cjs tests/accounts-ui.test.cjs`：`330/330` 通过；
  - 无头 Chromium + 独立 `GatewayServer` 实测 17 个变体聚合为 6 个基座模型、旧扁平 ID 自动投影及设置切换往返正常。

- 本地集成：`test_antigravity_model_collisions.py` 两项通过；覆盖正反目录顺序下同名同强度不丢模型，以及无歧义强度继续聚合。

## 影响

完全保留旧扁平 `modelId` 与手动 `MODEL_*` 枚举兼容；不改变其他客户端（Codex / Claude / DeepSeek / ZCode）模型逻辑与模块边界。与原生指令流程集成后的共享设置保存及 effort 传递见[参数契约修复](../bug-fix/2026-11-16-antigravity-effort-through-native-commands.md)。
