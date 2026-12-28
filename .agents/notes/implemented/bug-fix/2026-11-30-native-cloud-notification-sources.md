# Agent Note: 原生云电脑使用独立通知来源

Status: implemented

iOS 默认保持前台接收。用户另行开启[后台任务提醒](../feature/2026-12-13-ios-background-inbox.md)后，可在有限时间内完成在途读取，并按系统调度补收。

## 问题

Android 通知接收器只登记直连地址和 Cookie，原生云电脑不在该地址列表中，通知列表也仍通过 Cookie 请求。iOS 虽然能读取当前云页面的通知，但回首页关闭页面后不再保留该来源。已配对云电脑因此无法稳定参与首页未读摘要、通知列表和原生提醒。

## 决策

Rust 为已保存且已有完整配对证明的绑定提供独立的通知监听器，复用原中继认证和已有事件接口。监听器只允许 GET `/api/auth`、`/api/updates`、`/api/mobile/events` 和 POST `/api/mobile/events/read`，不提供页面、草稿、聊天读取或指令写入能力。不在显示目录时创建配对请求，不改变服务器权限，也不启动或切换 Agent。

独立监听器不等于独立上游连接。[云服务器固定版本](https://github.com/mc373906408/codex-mobile-bridge-server/blob/0d718a8b48cd7ffb2b70389c048464f783c9a2e3/internal/relay/hub.go#L281)在同一 binding 新传输认证时取消旧传输。因此原生端按 profile、binding 和凭据摘要共享底层 Relay；工作台与通知只分别持有自己的 scope 租约和回环 grant。关闭一个 scope 仅撤销它的监听器，最后一个租约退出才暂停传输。凭据变更会撤销旧代所有 grant，避免旧页面重新拨号；注销则清除该配置的全部 scope，其他配置不受影响。

通知来源通过既有只读目录的当前 active/access 记录选择绑定，并继续核对本地配对证明和电脑公钥。重新配对后，Vault 中保留的旧证明不能再次作为同一 archiveOrigin 的来源；已被当前目录替换的绑定同时退出传输池。电脑 offline 不移除来源，目录暂时失败也不把仍在使用的工作台授权当作已撤销。

通知监听器与聊天页面监听器分别持有随机原生 grant；回首页只关闭聊天页面，退出配置关闭对应通知来源。原生请求使用明确 grant，不回退 Cookie。Android 和 iOS 都在响应提交前核验当前来源；已移除绑定的迟到响应不能恢复摘要或推进游标。Android 云管理和通知来源共用串行原生调用队列，避免并发保存覆盖凭据档案。

事件仍使用原订阅、兼容读取、首次静默基线、增量游标、未读筛选、清空边界与来源静音规则。稳定 `archiveOrigin` 由云配置、电脑 ID 和控制公钥决定，回环端口和临时 grant 不进入去重身份。Android 检查点同时绑定保存的 binding；iOS 更换 binding 后重新建立静默基线。打开通知重新读取持久化的 profile、binding 和电脑名，再通过原生云打开流程核验，不依赖冷启动时已有内存来源，也不把 grant 写入路由记录。

[云通知即时唤醒与 Android 聊天直达](2026-12-05-native-cloud-notification-latency.md)补充同身份的当前工作台复用及首个文档路由；冷打开仍使用上述持久身份绑定。

来源初始化失败后不连续重试原生存储和目录操作；网络恢复、回前台与用户手动刷新可以重新取源。已建立来源仍由原接收器负责订阅恢复。iOS 在离开前台时取消来源读取并释放通知监听器；Android 后台沿用用户显式开启的常驻通知服务、通知权限和系统限制。普通 APK 不新增 Firebase，iOS 不新增 APNs，云服务厂商推送能力、签名和部署不由本次修改补齐。

## 既有记录核对

- [手机电脑列表调整](../feature/2026-12-01-mobile-cloud-computer-home.md)补充摘要图标的原生云导航、普通地址列表的历史污染处理与首页最近连接规则。

- [原生云入口恢复](../feature/2026-11-30-native-cloud-entry-restoration.md)部分重叠：聊天页面仍按用户选中建立监听器，本篇补充更窄的独立通知 scope。
- [网关更新订阅](../architecture/2026-11-30-gateway-update-subscriptions.md)及[原生通知兼容](2026-11-30-mobile-notification-subscription-fallback.md)部分重叠：继续复用 SSE 与明确不支持时的原读取，不把认证拒绝当作兼容回退。
- [通知来源选择](../feature/2026-10-28-mobile-notification-sources.md)、[Android 后台通知](../feature/2026-10-27-android-background-notifications.md)与[iOS 前台通知](../feature/2026-10-28-ios-theme-and-foreground-notifications.md)部分重叠：云来源使用稳定电脑身份，平台生命周期、用户选择和系统权限继续有效。
- [聊天阅读确认](2026-11-30-mobile-chat-unread-ack.md)互补：来源接入不改变服务器未读按事件计数和实际阅读确认的规则。活跃 proposed/rejected 检索没有需要替代或归档的同题提案。

## 备选方案

只读取当前聊天页可以少改代码，但关闭聊天后仍无法满足首页和后台接收。为每台电脑增加固定轮询可以独立于页面，却重复现有订阅与游标逻辑，因此复用原接收器。厂商推送可在进程不运行时提供系统投递，但需要独立的服务器能力、平台签名及用户授权，不能用本机通知创建或前台 HTTP 夹具替代其验收。

每个通知/页面监听器各建 Relay 可以直接沿用原对象寿命，但上游会把同 binding 的新 socket 当作替代连接，实际导致订阅和工作台互踢；共享连接、分别撤销 scope 保留了授权隔离，同时满足上游的单连接约束。

## 验证

Android 生产 Receiver 与 EventClient 的回环 HTTP 夹具覆盖无 Cookie 的双云来源、静默基线、增量事件、首页摘要、回环端口和 grant 重建不重发、单来源标记已读、来源移除后的在途响应、初始化离线后网络事件恢复，以及完整响应后的 grant 重验。全量 Android Java 生产源码通过现有 API 35/JDK 17 工具链编译。

iOS 生产通知函数使用真实 URLSession 和原生桥替身，覆盖直连旧协议、独立云来源、首页无聊天页面、多电脑、单来源已读、端口变化、来源移除、离线初始化无热循环、显式恢复及后台零读取。夹具保留 UIKit 控制器的 MainActor 隔离；未保留该隔离的 NSObject 替身会发生并发集合访问，不能作为产品缺陷。冷启动路由测试分别执行两端生产方法，验证持久账号和绑定身份及直连隔离。

Rust 回放使用生产 action、Relay、HTTP 多路复用和真实 WebSocket/Noise_KK 握手，并重放上游同 binding 替换旧 socket 的规则。旧实现打开工作台后产生第二次握手并关闭旧订阅，测试先红；修复后并发 HTTP 与原 SSE 订阅共用一次握手，关闭任一 scope 不杀另一 scope。回归另覆盖不同 grant 的权限隔离、凭据换代、保留旧证明时重新配对、离线来源、目录暂时失败、注销和跨配置隔离。共享全局工作台的测试使用明确的夹具作用域锁，普通并行 `cargo test` 也需通过，不仅使用串行测试参数。

Rust 使用既有锁定依赖和工具链，在任务级清洁环境成功；继承环境构建曾出现非 UTF-8 路径错误，未定位具体继承变量，不据此修改全局环境。HTTP 夹具的 Cookie 空值为 JSON null，断言明确处理 NSNull；不据此前的误报宣称旧版本泄露 Cookie。

验证材料位于 `.tmp/cloud-feedback-20261130/notifications/`。未读取真实云密码或令牌、登录账号、发送模型请求、修改运行配置或重启用户 App。真实用户云配对、系统前台横幅、Android 锁屏及厂商省电条件、iOS APNs 后台投递尚无本轮实机验收。

## 影响

已配对云电脑可独立参与原生通知来源、首页摘要和收件箱；切换聊天不再决定能否接收。代价是活跃接收期间每台已证明绑定持有受限回环监听器和现有订阅连接。Android 后台受原常驻服务和系统通知设置约束，iOS 仅保持前台及原有渠道能力，不承诺全平台后台推送。
