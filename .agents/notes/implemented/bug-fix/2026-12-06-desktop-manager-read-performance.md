# Agent Note: 桌面管理层通用读取耗时优化（去重鉴权探测、消除全量 deepcopy 与后台扫描降载）

Status: implemented

## 问题

1. **单次读取重复鉴权探测**：`DesktopSessions` 在 `detail` 与 `catalog(models)` 路径中连续多次调用 `_account_model_identity()`（5–7 次）；`catalog(skills)` 也绕回完整 `_catalog_models()` 校验。
2. **过度全量 `copy.deepcopy`**：`ModelStore.directory()` 与 `DesktopSessions._read()` 对刚读取的 JSON 结构与单读结果做全量深拷贝（此前 `cProfile` 显示单次请求可达 22,000+ 次 `deepcopy` 调用、约 590 KB 递归复制）。
3. **后台通知扫描拉取重型 `detail`**：`_list_activity()` 与 `channels.py::_scan_desktops()` 频繁回源完整 `detail`，在通知扫描阶段触发 2.4s `stage=scan` 告警。
4. **Antigravity 模型目录缓存周期过长**：默认 12 小时 TTL 导致上游客户端模型列表或名称变更后长时间不自动更新。

## 决策

- **轻量 JSON 复制与单读零拷贝**：`bridge/clients/codex/catalog.py` 在 `ModelStore.directory()` 改用 `_copy_json_value()`；`bridge/clients/manager.py` 在 `DesktopSessions._read()` 记录共享等待计数，仅多请求并发共享（或 `action == 'account'`）时执行 `_copy_read()`，单等待方直接返回结果。
- **按真实读取边界校验身份**：目录读取前捕获身份；缓存读取、额度覆盖、原生 RPC、缓存写入和模型展示投影后重验账号，发布时同时检查绑定代次与关闭状态。只去掉纯计算区间的重复探测，不用线程局部标记或是否等待锁推断身份仍然有效。`_project_environments()` 同批纯投影复用一次账号身份。
- **Antigravity 60 秒 TTL**：设置 `ANTIGRAVITY_MODEL_REFRESH_SECONDS = 60`，超时后在线读取自动刷新模型目录，上游不可达时仍回退保留 stale 缓存。
- **轻量后台通知详查通道**：`DesktopSessions.notification_detail()` 针对声明 `supports_lightweight_detail = True` 的适配器传入 `{'background': True}`；`_list_activity()` 对已有 `lastUserInputAt` 且非活跃的会话跳过 `detail`；`channels.py::_scan_desktops()` 优先调用 `notification_detail`。

## 备选方案

- **优点**：对全部桌面客户端（Antigravity、Claude、DeepSeek、ZCode）通用生效；保留并发读写隔离、写前校验（`0f8a54ad`）与离线回退；不改变对外 HTTP API 契约。
- **缺点与权衡**：
  1. 单等待方 `_read()` 省略 `_copy_read()`，要求管理层内部读取方不原地修改返回对象（并发共享与 `account` 路径仍保留深拷贝隔离）。
  2. 外部原生切号不会推进网关 `binding_epochs`，因此磁盘读取和写入后的身份检查不能由代次替代。缓存命中仍需入口和发布两次验证；冷目录额外验证 RPC 与写入边界。
  3. Antigravity 60 秒 TTL 缩短后，高频切换模型面板会触发轻量的本地语言服务轮询；离线/异常时降级至旧缓存。
  4. `_list_activity()` 与 `notification_detail()` 的最大降载收益需要适配器侧配合声明 `supports_lightweight_detail = True` 及返回 `lastUserInputAt`（未声明的适配器保持原行为不受影响）。

## 影响

- **上游 PR309 提交时报告的基准（不是本地修正后的性能承诺）**：
  - `detail`（229 条消息）：COLD `3,293 ms → 294.76 ms`（**11.17x**）；WARM `154 ms → 75.20 ms`（**2.05x**）。
  - `catalog(models)`：COLD `1,475 ms → 176.08 ms`（**8.38x**）；WARM `205 ms → 77.38 ms`（**2.65x**）。
  - `catalog(skills)`：COLD `640 ms → 184.62 ms`（**3.47x**）；WARM `167 ms → 72.26 ms`（**2.31x**）。
  - `tasks`：COLD `166 ms → 119.56 ms`（-28.0%）；WARM `76 ms → 74.04 ms`。
  - `notification_detail`（后台轻量路径）：COLD `110.95 ms`、WARM `18.47 ms`，消除 2.4s `stage=scan` 告警。
- 与现有 PR `#304`–`#306` 零文件冲突，可独立合并。

## 验证

已在当前 PR 分支执行：`python3 scripts/check-boundaries.py`、`tests/test_desktop_manager_perf.py`（8/8）、`test_desktop*.py`、`test_notification*.py`、`test_antigravity*.py`、`tests/test_pr297_safety_regressions.py` 及 note 格式/链接检查脚本。

本地边界回归 `test_model_read_boundaries.py` 覆盖磁盘读写切号、无锁竞争条件读取、原生 RPC 切号、同账号重绑、刷新谓词和展示投影期间切号；刷新失败保留同账号原目录与时间戳。缓存命中身份检查按必要 I/O 边界计数，不以减少次数压过隔离要求。
