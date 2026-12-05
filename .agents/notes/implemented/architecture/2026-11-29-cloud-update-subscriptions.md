# Agent Note: 云监听器共享变化采集与订阅

Status: implemented

## Problem

手机的通知、活动及会话各自轮询。同一电脑被多个 App 查看时重复读取，空响应仍导致网络和界面工作。

## Decision

在共用 HTTP 处理器增加有界事件流；云接入经 VNT 上的 Noise 协议传输。组装层复用上游已有的通知代次、会话版本和活动读取，按来源共享采集，只发送失效信号，正文继续由既有 HTTP 接口核验后读取。没有原生变化信号的来源保留有界版本探测或共享活动读取，不能宣称整个上游零轮询。无订阅立即释放采集工作。

`UpdateBroker` 按规范化 spec 共享来源，最多 48 条事件流和 128 个来源工作线程，只保存来源最新代次而不为慢消费者积压事件。首次探测完成后才发送初始失效信号，避免首次读取与订阅建立之间漏变化；最后一个引用取消后停止采集，最后一个引用释放后来源线程退出；共享监听器关闭只释放自己的订阅，由所属网关最终关闭管理器。单主题 GET 来源失败结束响应，批量 POST 与 WebSocket 报告 unavailable，并由有界来源退避恢复。

`GatewayServer` 和 `bridge/api/cloud_updates.py` 提供 `/api/cloud/events`，沿用登录、Host/Origin 与访问核验，并在持续输出时复查授权。协议只允许通知、客户端列表、会话、队列、代理、活动与经过本地授权的终端标识，发送 SSE `data: changed` 和 12 秒注释心跳，复用既有加密逻辑流。通知用事件代次并每秒检查配置文件元数据；会话用上游版本源；活动每五秒执行一次同 spec 共享的被动读取。不同活动集合仍是不同来源，未实现全局集合合并。

直连和云监听器共用 `UpdateBroker` 与来源实现，保留各自登录、Origin、CSRF 和本地授权。Flutter 的 `/api/cloud/events` 与原生网页的 `/api/updates` 先规范化主题，再共享采集；终端以登录身份额外隔离。账号云接入仍只使用 VNT，不增加旧传输回退。

[桌面事件总线](2026-11-30-desktop-event-bus.md)供本机和云模式的桌面管理界面共用，并替换云推送的固定绑定读取；手机逻辑流仍由本篇持有。

## 当场审计

- [云监听器组装](2026-11-02-cloud-listener-injection.md)：部分扩展云专用处理器与来源注入，继续隔离直连认证。
- [统一维护范围](../process/2026-11-30-unified-maintenance-scope.md)：本机、直连和云的共用行为在共享模块维护。
- [持久中继](2026-11-05-persistent-relay-v2.md)：复用有界逻辑流、取消及加密顺序，不增加连接上限。
- 无重复或失效提案需要拒绝或归档。

## Alternatives considered

- 每个 App 独立等待能减少空 HTTP 请求，但重复采集仍随 App 数量增长；采用同来源共享采集。
- 让每个客户端适配器都主动发事件可覆盖更多来源，但各适配器的信号能力不同。此手机订阅复用已有信号和有界版本探测；桌面管理总线独立处理窗口与托盘的状态变化。
- MQTT 提供独立主题分发，但当前数据已经走加密 WebSocket；用户选择复用现有连接，避免额外 Broker 与协议维护。

## Testing

`test_cloud_updates` 与 `test_cloud_assembly` 共 13 项回归覆盖共享来源、有界容量、空闲无事件、合并变化、最后引用取消、监听器关闭和生产回环 HTTP 的认证、事件、断开清理及会话撤销。`scripts/test-backend.py --source-only -p 'test_cloud*.py'` 的 144 项云回归通过。末次仅增加撤权断言，定向重跑通过。`scripts/check-boundaries.py` 通过，仍为 22 条原有边界例外。日志在 `.tmp/cloud-suite.log` 与 `.tmp/event-final-focused.log`。

本机按 [Local 安装流程](../process/2026-11-14-local-macos-signing.md) 原位更新 `Codex Mobile Bridge Local 2.2.2`。实际冻结包的三个变更模块与构建快照一致；签名、HTTPS、隔离启动和资料目录中的活动网关均通过核验。首次重连等待 macOS 钥匙串授权，复核时云中继已连接、HTTPS 隧道就绪，2 条配对记录、自启动和 12 个配置文件摘要保持一致。旧包在 `.local/client-backups/20261129-before-event-subscriptions/`，构建与安装证据在 `.tmp/event-client-deploy-20261129/`。

当时笔记格式与归档封印校验通过；全树链接校验将媒体笔记的“本机路径”示例识别为文件链接。

## Consequences

同一 spec 的多个 App 共用采集，并在空闲时避免反复读取正文；新增来源线程和逻辑流的生命周期、订阅容量及三端配套要求。上游部分来源仍需版本探测，实时性继承来源能力。事件仅表示需要重读，不能直接授予操作权限。

本机网关已更新；未验证真机订阅、公网带宽及 200 人容量。若来源探测成为实际瓶颈，优先复查上游原生事件接口和活动集合共享粒度，不以增加协议替代性能测量。

## VNT 传输归属

云连接的承载、固定入口、作用域和生命周期由 [VNT 统一云传输](2026-12-02-vnt-cloud-transport.md)持有。本篇保留仍有效的业务、权限、事件或安装约束与原阶段验证；旧传输及其产物不再代表现行云连接。

手机云通知改走绑定级 HTTPS/SSE；会话、活动及其他业务更新仍在原流。见[云通知和打洞预算](2026-12-05-cloud-notifications-and-vnt-probe-budget.md)。

双接口整合及本轮验证见 [v2.2.3-preview.1 合并](../process/2026-12-03-upstream-v2.2.3-preview1-integration.md)。
