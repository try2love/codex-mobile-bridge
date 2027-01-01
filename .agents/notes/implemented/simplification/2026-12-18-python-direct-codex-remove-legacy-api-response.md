# Agent Note: 移除 Python Direct Codex 旧 API 退休响应

Status: implemented

## Problem

Python Gateway 的 Direct Codex 会话连接和写入实现已经删除，但旧 URL 仍由 Python 显式识别，并返回 `410 direct_codex_retired`。这保留了旧 API 的状态码和错误码契约，使迁移后的客户端仍看到一层已退役 API，而不是仅面对新 Rust 连接路径。

## Decision

Python Gateway 不再为旧 Direct Codex 连接和写入 URL 提供专用兼容响应。Direct 旧请求返回通用 `404`，不再带 `direct_codex_retired` 错误码；不连接 Rust、不重放请求、不启动或回退 Python runtime。旧 `/cli-network` 路由分支删除；共享 `/reconnect` 仅保留 Hosted/Desktop 操作，Direct CLI 记录不进入该恢复逻辑。

共享会话路由匹配器不再登记 `/cli-network` 路径；访问该旧 URL 与其他未知路由一样返回通用 `404`，不再保留已退役操作的路由兼容标记。

旧 `/api/codex/entries` SSH/WSL Direct 入口也不再作为空列表兼容端点注册。Python Gateway 不扫描、列举或连接旧 Direct Codex 目标；已认证的旧读写请求均按未知路由返回通用 `404`。

内部 `DirectCodexRetiredError` 仍作为旧 Python service 操作的 fail-closed 守卫，HTTP 层将其映射为通用 404；这不暴露旧 API 契约。已保存的本机 Direct CLI 历史仍只读，Rust Gateway 当前的 `app-server proxy --sock` 连接和 Hosted/账号生命周期路径不变。

## Existing decisions reviewed

- [Python Direct Codex Gateway 退役](2026-12-18-python-direct-codex-gateway-retirement.md)继续规定 Python 不得恢复 Direct 会话功能；本篇只收窄旧 HTTP 兼容响应。
- [Python Direct Codex session runtime 隔离](2026-12-18-python-direct-codex-session-runtime-separation.md)继续规定 Hosted owner 必须显式注入；旧 Direct API 错误契约现由本篇取代。
- [Direct Codex 旧连接回退退役](2026-12-17-codex-direct-connection-retire-legacy-fallback.md)的 Rust 现有 socket、`--sock` proxy 和 fail-closed owner 核验保持有效。

## Alternatives considered

保留专用 `410` 与错误码可以更清楚地提醒旧客户端升级，但会继续维护被明确要求删除的旧 Direct API 契约，因此不采用。静默成功、转发至 Rust 或重新启用 Python fallback 会掩盖旧客户端状态，并可能导致写请求重复执行，因此均不采用。

## Consequences

旧 Python Direct Codex 连接和写入调用现在表现为通用接口不存在；旧客户端需要升级到 Rust 客户端，不会得到状态码适配、请求转发或 Python fallback。旧 `/cli-network` 路径不再由共享路由匹配器注册。只读历史、Codex Hosted/账号管理、Claude/IDE 与 Rust Direct Codex 当前连接不受影响。

## Verification

Python 回归中，完整 `test_bridge.py` 139 项、`test_cli_bridge_integration.py` 6 项、`test_wsl_entries.py` 7 项及 `test_desktop_project_http.py` 4 项通过。测试覆盖旧 reconnect、网络恢复、Direct 写 URL 的通用 404、认证/CSRF、只读历史，以及不 attach、不连接原生 Codex、不读取 SSH/WSL 会话库存。`npm run verify-notes` 检查 499 篇笔记通过，`git diff --check` 通过。合成测试不连接用户会话、Codex daemon、SSH 或 WSL。

2026-12-19 再次移除 `/api/codex/entries` 的旧空列表响应与路由注册。`PYTHONPATH=tests python -B -m unittest test_bridge.HttpTests.test_retired_wsl_registration_routes_are_not_exposed test_cli_bridge_integration test_codex_cli_session` 的 18 项通过，确认未认证读取/写入仍受登录保护，已认证旧读写请求均返回通用 `404`，且不调用入口列表、扫描或配置方法；本机 Direct 历史只读、旧 reconnect 与网络恢复 URL 不连接旧 Python runtime。`bash scripts/cargo-linux.sh test --locked -p bridge-codex` 在 Linux ext4 构建副本上 86 项通过、1 项忽略，覆盖现有 socket `--sock` 连接及无 socket/旧 standalone 与 PID 标记时拒绝启动回退。`npm run verify-notes` 的 502 篇笔记校验和 `git diff --check` 通过；未连接真实 WSL、SSH 或 Codex 会话。
