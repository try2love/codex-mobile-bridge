# Agent Note: iOS 通过系统后台刷新接收任务提醒

Status: implemented

## Problem

iOS 在失去前台时立即撤销所有收件箱读取。任务状态变化已经触发请求时，切到其他应用会丢掉该次提示。回到前台重新建立静默基线又会跳过间隔内的消息。个人构建没有可用于远程提醒的 APNs 签名与服务。

## Decision

设置中的「后台任务提醒」独立选择，初始关闭。只有用户选择并允许通知后，才把已有登录和已建立静默基线的来源纳入后台刷新。每次退出前台都停止实时订阅。开启后台提醒时，仅借用 UIKit 的有限时间完成已发起的收件箱读取和系统通知提交，结束或超时立刻释放。

进入后台后，主 App 向 iOS 申请一次 [BGAppRefreshTask](https://developer.apple.com/documentation/uikit/using-background-tasks-to-update-your-app)。任务启动时重新申请下一次。每次授权只读取已选择来源的增量快照，直连复核原 WebKit 登录，云来源重新取得已验证账号和绑定的通知权限。此路径不启动工作台、Agent、SSE 或重试循环。换绑、移除、撤权和静音使各自的基线失效。请求代际阻止已过期任务推进游标或干扰后续读取。

回到前台时，开启前台提醒的用户可补收此前漏掉的通知。后台和恢复补收仅展示每个来源最近一条符合条件的未读事件，网关标为一小时前的事件保持静默。通知仅包含通用状态和来源应用，正文留在收件箱。后台通知提交失败时保留原游标。游标表示接收进度，不会标记已读、答复或批准操作。

## Alternatives considered

- APNs 可以由系统投递实时提醒。签名与发送服务缺失时，普通构建仍需要一条可运行的接收路径。
- 沿用 Android 常驻服务可以持续订阅，但 iOS 会挂起普通后台应用。通过音频或定位维持连接不符合本应用用途，且增加耗电。
- 单纯回前台补收无需后台运行，但无法在使用其他应用时提示已到达的待办。

## Related notes

[前台通知](2026-10-28-ios-theme-and-foreground-notifications.md)与[原生云来源](../bug-fix/2026-11-30-native-cloud-notification-sources.md)仍规定默认生命周期和权限。本篇补充用户明确选择后的例外。[逐来源开关](2026-10-28-mobile-notification-sources.md)同时约束后台接收。[Android 前台服务](2026-10-27-android-background-notifications.md)保留原规则。没有同题的待评提案。

## Testing

运行 `python3 -B scripts/test-ios-events.py` 和 `python3 -B scripts/test-ios-notification-sources.py`。Swift 夹具替换系统调度与通知中心，使用真实 URLSession 回环请求，覆盖默认关闭、云来源重授、在途收尾、超时取消、旧回调、静音、游标回退、提交失败和恢复补收。

iOS 26.2 登记模拟器使用独立应用标识、合成来源和系统通知中心。直连首次静默，已有请求等应用进入后台后才返回，系统在另一个应用上方展示任务横幅。另一次由夹具在后台调用刷新处理函数，回读系统只有一条对应的提醒。未使用 Apple 远程推送、真实账号或生产网关。

## Consequences

系统决定[何时执行刷新](https://developer.apple.com/documentation/backgroundtasks/choosing-background-strategies-for-your-app)。应用不能保证提醒时延。系统限制后台刷新、锁屏导致登录材料不可用或用户强制退出时，消息可能要等下次打开应用。模拟器验收只证明应用逻辑、后台切换和本地通知展示，系统自然唤醒频率与锁屏可达性仍需在真机上核对。
