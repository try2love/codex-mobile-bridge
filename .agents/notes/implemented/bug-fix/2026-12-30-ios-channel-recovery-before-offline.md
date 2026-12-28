# Agent Note: iOS 信道失败时先竞速再退回离线阅读器

Status: implemented

## Problem

当前信道硬失败时，验证探针要跑满 12 秒（3 次 4 秒超时）才报第一次失败，再等 1.15 秒确认、再跑第二轮 12 秒验证，之后才触发原生并行竞速。已连上的页面里，挂在中继信道上的 GET 请求没有等待计时器，请求不返回时不会主动竞速。

重载页面时，`didStartProvisionalNavigation` 把 `pageReady` 置为 false；导航失败后 `showConnectionError` 因为 `knownConnection` 自动打开离线阅读器。离线阅读器的 `clear()` 会清掉 `connectionError`、`web` 和 `generation`，并取消刚发起的 `raceChannels`，竞速没有机会运行。

## Decision

- 第一次验证失败就调用 `autoRoute('retry')`，让原生层并行探测候选入口；1.15 秒确认只决定何时把页面标成断线，12 秒定时器保留为原生无响应兜底。
- 原生 `verify` 的 `sweep` 使用 5 秒预算，单条信道 4 秒超时即回报失败。
- 已连上的 peer 上的 GET/HEAD 请求挂起超过 5 秒，且期间没有成功流量时，触发一次竞速，沿用 60 秒冷却；成功流量、请求结束或切换信道时清理计时器。
- 新增 `autoChannelCandidates()`，统一判断「前台 + 自动模式 + 有信道记录 + 存在当前规则允许的候选入口」。`checkChannels` 的 `!pageReady` 分支复用它；`showConnectionError` 只在没有候选时才自动打开离线阅读器；`raceChannels` 的 `exhausted` 在 `generation`/`origin` 未变、`connectionError` 存在且 `pageReady` 为 false 时再调用 `offlineList(automatic:true)`。
- 候选过滤沿用现有规则：当前是局域网入口时允许其他入口，当前是公网入口时只允许 Wi-Fi 下的局域网入口。没有扩展公网到公网的故障切换。

## Alternatives considered

- 只缩短验证超时：第二次验证仍要等待，且挂起请求没有机制触发竞速。
- 在离线阅读器里保留竞速任务：`clear()` 会销毁页面和连接上下文，任务无法安全恢复。
- 每次挂起请求都立刻竞速：没有冷却会造成频繁探测，5 秒窗口与 60 秒冷却平衡恢复速度和开销。
- 公网到公网自动切换：属于独立的信道选择策略，本笔记不改变现有候选规则。

## Consequences

- 弱网硬失败恢复从约 25–40 秒缩短为一次验证超时加一次并行竞速 RTT；挂起请求 5 秒后开始竞速。
- 重载失败且存在候选入口时不再立刻落入离线阅读器；竞速全败后才自动打开离线阅读器。
- 无候选入口、手动模式、后台状态和非前台页面保持原行为。
- 未在真机上复测重载切换；`xcodebuild` 编译和 JS 单测覆盖主要路径。

## Verification

`mobile/tests/channel-link.test.cjs` 与 `channel-handoff.test.cjs` 共 16 项通过，覆盖首次失败立即竞速、挂起 GET 5 秒竞速以及既有候选规则。`xcodebuild` Release iphoneos 编译通过。

## 相关记录

- 信道选择和竞速的既有实现由 `mobile/shared/web/channel-link.js` 与 `mobile/ios/BridgePreview/App.swift` 提供；本笔记只新增提前触发和离线阅读器兜底顺序。
