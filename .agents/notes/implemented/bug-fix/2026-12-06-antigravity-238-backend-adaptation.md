# Agent Note: Antigravity 2.38 占位模型、planExecute 与 Swarm 看板后端适配

Status: implemented

## 问题

1. Antigravity 默认配置中的 `MODEL_PLACEHOLDER_*` 占位标识在 `cli_session.resolve_model_display()` 中直接返回原枚举字符串，导致会话无法展示可读模型名，也无法在 `current_model_quota()` 中匹配对应的 `5h`/`weekly` 额度池。
2. `store._parse_annotation_pbtxt()` 与 `cli_session.waiting_state_by_cid()` 忽略了原生 `plan_execute` / `planExecute` 标记，会话对象未透传该状态。
3. Swarm 看板 `read_task_detail(..., 'swarm:board')` 直接采信 `members.json` 残留的 `phase: "RUNNING"`，在会话已离线或数据库 `IDLE` 后仍显示运行中；子代理 `transcript.jsonl` 存在 `truncated_fields` 或单行超过 64 KiB 时未回填 `transcript_full.jsonl` 或直接被丢弃。

## 决策

按 [@windowmmk 的 #328](https://github.com/try2love/codex-mobile-bridge/pull/328) 用统一差异格式记录已证实的修改。先排除共同首尾，避免重复行导致单行更新被计为整段替换。行数独立于预览长度。公开详情只清理返回副本里消息和轮次的内部字段，历史分页仍能读取完整差异。不凭多个工具的返回顺序猜测成功归属。

按 [@windowmmk 的 #329](https://github.com/try2love/codex-mobile-bridge/pull/329) 区分执行状态与用户选择。共享编辑器展示原生计划状态，只有显式选择或真实协作模式才能影响下一次发送。暂停和恢复分别读取能力，兼容缺少恢复字段的旧暂停记录，已运行的目标不提供恢复操作。Antigravity 显式报告不可恢复，DeepSeek 可单独允许恢复。子任务数不变时保留原按钮内容。

- `cli_session.py`：仅从已缓存或实时 `clientModelConfigs` 构建无歧义的 `_native_model_cache`，精确反查 `MODEL_PLACEHOLDER_*` 对应的 `base_id`/`effort`/`name`（严格不按模型家族猜测，未知标识维持原样），并在 `current_model_quota()` 复用反查结果。
- `store.py` & `cli_session.py` & `adapter.py`：解析 `.pbtxt` 与实时 `annotations` 的 `planExecute`（bool）并在 `_session()` 中只读透传，与手动 `/plan` `workMode` 严格隔离。
- `store.py`：对 `swarm:board` 结合 `conversation_summaries.db` 与 `running_cids` 校正过期 `RUNNING` 阶段；为子代理日志增加 64 KiB 有界内的 `transcript_full.jsonl` `truncated_fields` 回填，以及单行超 64 KiB 尾部降级预览。

超长子代理记录的尾部判断忽略末尾 LF/CRLF 记录结束符，避免把唯一的结束换行误判为可跳过的半行边界。存在后续完整记录时仍丢弃开头半行并解析完整记录；读取上限保持 64 KiB，不重新读取整个日志。

在线详情的显示名称为空或仅等于原始模型标识时，使用既有 `refresh_if_unknown` 精确目录反查补齐首次响应。占位标识作为回退文字不代表名称已经解析成功；未知模型保留原标识，离线详情不触发原生读取，展示投影不修改保存的模型选择。

## 备选方案

曾考虑依据枚举前缀或 `quota.py` 按模型家族猜测占位模型名称，但会破坏未公布/新占位模型不误报的原则，故坚持仅做精确配置反查。

## 影响

补齐 Antigravity 2.38 后端元数据与看板状态准确性，保持只读与写前校验分离不变。

## 验证

相同内容、单行修改、长重复上下文、纯插入和删除、预览截断、失败回执及重复读取均有覆盖。检查公开详情后再读历史文件正文，验证缓存保留修改记录。

共享模式测试覆盖未选择、手动选择、原生计划、暂停和受阻目标。复现执行中状态改变发送参数、仅允许恢复的目标没有入口，修复后两类用例均通过。

已在独立 PR 分支执行 `scripts/check-boundaries.py`、`test_antigravity*.py`、`test_pr297_safety_regressions.py` 与笔记格式校验，并验证可与性能优化 PR 无冲突合并。

超长日志回归覆盖无结束换行、LF、CRLF、64 KiB 输出边界及其后跟随完整 JSONL 记录；LF/CRLF 修前丢失尾部，修后保留。

首次详情回归从空模型目录缓存进入生产 `adapter.call("detail")`，验证首次即可返回精确名称、保存选择不变、未知标识不猜测及离线零 RPC；修前需要第二次请求才显示名称。
