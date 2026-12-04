# Agent Note: 核心桌面收据隔离、Relay/WS 路由对齐与资源泄漏修复

Status: implemented

## 问题

1. `manager.py` 的 `requests.sqlite` 缺乏按 provider / 会话的归属隔离，且不复核 Hook 队列实时消费状态，导致 Antigravity 的 `queued` / 未知收据跨供应商阻塞 `revert` 与所有桌面端的 `archive`。
2. `manager.py` 对 Antigravity 直接 `/goal` 路由校验要求与适配器 `operation == 'set'` 互斥；`DesktopWorkspace` 缺少 `local = True` 触发终端 HTTP 500；`Notifications._mobile_snapshot()` 对独立实例 ID 抛出 `KeyError`。
3. `httpd.py` 的桌面终端 WS 升级正则遗漏 `antigravity` / `zcode`，Codex WS 未按实例前缀校验启用开关，`updates.py` 排斥 `zcode` 终端订阅，`relay/protocol.py` 缺少 Antigravity 原生写/读路由。
4. `manager.py` 存在解锁访问 `self.adapters`、`refresh=True` 在 `surface=None` 时丢失、`_catalog_models` 丢失 `currentEffort`、`>300` 旧会话无法经 `resolve_session` 查找、`_model_live` 跨表面误判等问题；多处 HTTP 请求未关闭 `HTTPError`、SSE 槽位与 WS 缓冲读存在泄漏或停滞，测试在默认 `umask 0002` 与缺失可选 `noise` 依赖下缺乏隔离。

## 决策

- 在 `requests.sqlite` 引入独立的 `request_owners (id, provider, sid)` 表做归属过滤（保持现有 `request_scopes` 仅用于 Claude WSL，严格兼容 `2026-10-25-wsl-account-management.md`），并对 Antigravity Hook 排队列实时复查 `adapter.hooks.get_queued_items()`（Hook 不可用时 Fail-Closed）；放行 Antigravity 直接 `/goal` `operation == 'set'`。
- 为 `DesktopWorkspace` 补齐 `local = True`；安全读取 `snapshot['unread'].get(row['id'], 0)`；统一对齐 `antigravity`/`zcode` 的终端 WS 与 `updates.py` 订阅，修复 Codex WS 启用开关与共享中继路由表；全面使用 `self.adapters.lock` 保护适配器映射。
- 限制仅对 `provider == 'antigravity'` 在 `surface is None and refresh` 时透传 `{'refresh': True}`，确保兼容 `test_disabled_observers.py` 的既有合约；保留会话 `currentEffort` 与超 300 条旧会话 `resolve_session` 回退、`?id=` 透传至 `tasks`、`HTTPError` 资源释放、SSE 槽位释放与权限复检、WS `_has_input()` 排空、`assets.py` mtime 缓存与测试 `umask`/`noise` 隔离。

## 验证

在独立 PR 分支执行 `scripts/check-boundaries.py`、`node --check bridge/clients/deepseek/host.mjs` 及桌面核心／中继／云端／Codex／模块边界单测，并同步校验 `test_antigravity_adapter.py` 与 Antigravity 后端 PR 的跨分支合并兼容性。

## 备选方案

本轮集成保留本 PR 的主体方案，没有重新选择平台或接入路线；缓存、Hook 和队列恢复的实际备选与取舍见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。

## 影响

新收据可按归属隔离；历史无归属未知收据继续保留保护。静态资源按内容核验以消除元数据相同的陈旧版本，代价是增加内容读取。 后续修正与验证范围见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。
