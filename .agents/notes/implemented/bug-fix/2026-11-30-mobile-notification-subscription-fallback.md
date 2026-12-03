# Agent Note: 原生通知兼容不支持更新订阅的网关

Status: implemented

## 问题

原生通知改用 `/api/updates` 后，Android 在旧网关返回 404 时只重试订阅，iOS 和 HarmonyOS 直接结束接收。三端都无法读取初始收件箱，也不能继续接收旧网关已有的增量通知。

## 决策

`/api/updates` 明确返回 404、405 或 501 时，当前接收器改用原 `/api/mobile/events` 读取。Android 用独立的订阅能力异常区分握手失败与回调中的收件箱失败，收件箱 404 不能改变订阅模式。Android 和 HarmonyOS 继续按网关提供的 `longPoll=60`、`streamId` 和 `revision` 协商原长轮询；没有有效协商时使用原定时读取。iOS 复用原前台三秒读取及既有请求合并。模式只属于当前接收生命周期，不写入电脑、认证或用户通知偏好；临时 500、超时和连接失败继续退避重试订阅。

401、403 停止当前通知接收，不能用兼容读取绕过拒绝。iOS 在提交订阅拒绝状态前重新检查当前 Cookie、前台及代际，旧登录或取消后的响应不能清除新连接的摘要。Cookie 换代使旧读取失效时返回取消，不合成为当前登录的 401；通知回调只释放旧请求和合并队列。三端继续复用既有静默基线、游标提交、未读筛选、来源选择和取消检查。

iOS 在原生 `rememberConnection` 核验当前 Cookie、登录与可信设备成功后清除该地址的拒绝状态。绑定变化或此前被拒绝时，仅重建该地址的通知流与静默基线，取消旧读取；其他电脑继续接收。不依赖 `mobileRoutes` 注册，也不要求切换前后台，旧网关与同 Cookie 重新认证均可恢复。普通 `sync` 不清除认证拒绝，未经认证的重试不能绕过停读。

HarmonyOS 的 RCP 在请求结束前先交付正文块，因此 JSON/HTML 错误正文不能通过 SSE 解析异常遮蔽最终 HTTP 状态。接收器忽略已判为无效的正文片段，待现有有界请求返回后优先处理能力缺失和认证拒绝。回退不增加新的平台 API，检查点仍使用显式字符串键。

原生网络入口继续限定在现有 `GatewayURL`/`GatewayUrl`、Cookie、Origin 和禁止重定向机制内。Cloud Web 与 Noise/P2P 的页面宿主不由原生通知接收器接管，不把网页身份当作原生绑定。

## 既有记录核对

- [网关更新订阅](../architecture/2026-11-30-gateway-update-subscriptions.md)部分重叠：本篇补充原生订阅能力缺失时的兼容路径，现代网关继续使用原订阅。
- [通知来源选择](../feature/2026-10-28-mobile-notification-sources.md)与[事件独立保留](2026-11-08-independent-mobile-notification-events.md)继续约束本地选择、首次基线、未读及呈现身份。
- 活跃笔记检索未发现同题未决提案或被完全替代的决定，无归档或删除。

## 备选方案

所有失败都改为旧读取，可以在故障后尽快恢复，但会把认证拒绝与瞬时网络故障错误记为能力缺失。仅对明确不支持状态启用回退，保留安全边界和现代订阅的恢复机会。

要求用户先升级全部网关可以避免双协议维护，但新客户端连接仍可正常提供通知收件箱的旧网关时会丢失现有功能，因此保留既有读取协议。

## 验证

Android、iOS 和 HarmonyOS 的生产通知入口夹具先复现旧网关无法建立基线，再验证 404/405/501 后的静默初读、新事件、认证拒绝和临时 500 后重试订阅。Android 验证长轮询协商、同游标未读变化及取消；iOS 验证真实 URLSession、生产 `rememberConnection`、旧读取撤权和取消后的迟到响应。无 `mobileRoutes` 的旧网关在同前台换 Cookie 后不恢复的问题先红后绿；旧身份迟到响应不拒绝新身份，当前 401 停读，以及同 Cookie 重新认证后的静默恢复均通过。HarmonyOS 验证错误正文先于状态、长轮询参数、已读事件及解绑后的迟到响应。

`scripts/test-mobile-events.py`、`scripts/test-mobile-session.py`、`scripts/test-ios-events.py` 和 `scripts/test-ios-notification-sources.py` 通过；移动端 Node 与 HarmonyOS 通知共 98 项通过。JVM 测试复用并校验本地已有的固定 JSON JAR，不安装新依赖。测试脚本允许通过 `BRIDGE_MOBILE_TEST_WORK` 将本轮产物放到独立 `.tmp/` 目录。

## 影响

现代网关仍保持订阅空闲时无收件箱重复读取；旧网关恢复已有通知能力，代价是继续承担旧协议的长轮询或前台定时读取。未访问真实云账号、未启动或关闭原生 App，通知系统送达与真机省电行为仍不在本轮夹具的验证范围内。
