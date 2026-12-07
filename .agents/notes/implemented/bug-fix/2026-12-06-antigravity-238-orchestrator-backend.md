# Agent Note: Antigravity 2.38 两层 Orchestrator 适配、轻量后台 detail 与 lastUserInputAt 读取

Status: implemented

## 问题

1. Antigravity 2.38 原生 `clientModelConfigs` 仍残留已下线孤儿 `Orchestrator (Argon)`；同时新版客户端将 Orchestrator 拆为“规划模型（含 `Gemini 4 Neon`、`Gemini 4 Carbon`、`Claude Opus 5.5` 等）+ 思考强度 + 执行模型（如 `gemini-4-hydrogen-high`）”两层结构，旧扁平模型识别既会露出失效的 `Argon`，也无法选择规划思考强度或发送 `plan_execute_config.execution_model`。
2. `AntigravityCli.resolve_model_display()` 与 `_raw_model_for_commands()` 在 `_base_cache` / `_variant_cache` 未预热时会跳过新鲜的 `_user_status_cache`；`AntigravityStore` 未读取 `last_user_input_time`，`Antigravity` 适配器未支持 `background=True` 轻量 `detail`，无法配合管理层（`DesktopSessions`）跳过通知扫描与活动摘要的重型调用。

## 决策

- **动态过滤孤儿并构建两层 Orchestrator（`bridge/clients/antigravity/cli_session.py`）**：
  - 零硬编码：从启用非 Orchestrator 模型与 `groupedModels` 动态校验有效基础模型，过滤无对应基础模型的孤儿 `Orchestrator (Argon)`。
  - 从启用条目与 offload 提示动态识别执行模型（如 `gemini-4-hydrogen-high`），合成 `orchestrator:<base_id>`（含 `orchestrator: True`、`plannerName`、`plannerModelId`、对应 `efforts` 及精准额度窗口匹配）。
  - 保留旧原生扁平标识（如 `gemini-pro-orchestrator-neon`、`gemini-pro-orchestrator`、`MODEL_PLACEHOLDER_M537`、`MODEL_PLACEHOLDER_M667`）向下兼容与非冲突反向查表；仅对两层组合变体通过 `SendUserCascadeMessage` 发送 `cascade_config.planner_config.plan_execute_config.execution_model`。
  - 在 `resolve_model_display()` 与 `_raw_model_for_commands()` 复用有效期内 `_user_status_cache` 建立本地索引，避免重复触发完整目录拉取。
- **配合管理层后台轻量读取（`bridge/clients/antigravity/adapter.py`, `bridge/clients/antigravity/store.py`）**：
  - `Antigravity.supports_lightweight_detail = True` 响应 `{'background': True}` 跳过 `account_scope()`、`resolve_model_display(refresh_if_unknown=True)`、`context_window_metadata()` 与 `current_model_quota()`。
  - `AntigravityStore` 在 `conversation_summaries` 存在 `last_user_input_time` 列时读取并输出 `lastUserInputAt`（兼容旧库无该列结构）。

## 备选方案

曾考虑只硬编码黑名单过滤 `Argon`，但无法在服务端升级/改名时保持可用，也无法支持 `Claude Opus 5.5` 作为 Orchestrator 规划模型以及不同思考强度的 `plan_execute_config.execution_model`。

## 影响

- 本 PR 单独合入或与核心管理层性能优化 PR、前端 UI 分组 PR 协同合入均可正常编译与运行；写前校验（`0f8a54ad`）与既有 Antigravity/Desktop 契约保持不变。
- 本 PR 与 `#304`、`#306` 修改同组 Antigravity 后端文件；如在 `#304` 与 `#306` 之后合并需按 `#304` → `#306` → 本 PR 顺序处理少量上下文重合。

## 验证

已在当前 PR 分支独立执行：`python3 scripts/check-boundaries.py`、`tests/test_antigravity_238_orchestrator.py`（6/6）、`tests/test_pr297_safety_regressions.py`、`test_antigravity*.py`、`test_desktop*.py` 及 note 校验脚本。

兼容性边界由[原生模型权威记录](2026-12-07-antigravity-native-model-authority.md)进一步约束：仅缺少基础模型不再过滤合法原生条目，原实现的目录缺席推断被明确替换元数据取代。

两层组合的名称/描述推断也由上述原生模型权威记录取代：当前保留原生 Orchestrator 和已声明思考变体，不合成未确认的执行配置。原六项测试中组合推断断言已改为验证原生映射和拒绝猜测，后台轻量与数据库兼容用例保留。
