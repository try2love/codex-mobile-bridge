# Agent Note: 鸿蒙自部署换线、附件续传与应用更新

Status: implemented

## Problem

鸿蒙已有云连接和离线记录，仍缺 Android 的自部署信道聚合、普通附件暂停恢复和应用内更新。直接重载网页会丢失当前 DOM 与输入状态；未核验的网关目录不能授予跨地址登录；将 Android 安装 Intent 或特权 HAP 安装器照搬到普通鸿蒙应用不可行。

## Decision

`GatewayChannels` 沿用 Android 的根令牌、每地址派生令牌、cookie-free challenge/HMAC 证明、已认证目录更新与有界竞速。根令牌进入 Asset Store，普通 preferences 只保存目录与选择。候选地址必须实际通过证明后才能成为已验证别名；不能仅因目录发布了一个 URL 就覆盖或合并另一台已保存电脑。禁用选择与自动/手动模式绑定稳定设备身份。

`ChannelSession` 复用原封不动的共享 `channel-link.js`：页面保留原 origin、DOM、草稿和缓存，通过随机 nonce 约束的辅助 ArkWeb 及 MessageChannel 切换 API 传输。辅助页面没有原生能力；仅接受本次待提交目的地址，拒绝其他弹窗与 TLS 错误。原生重新约束 LAN/公网政策，禁止公网间自动跳转；云连接完全不参与。切换中旧读取消，结果未知的写入不自动重放。Cookie 写入与回滚核对原、目标存储槽及当前文档代际，别人新写的绑定不被回滚覆盖。

离线档案在新路线独立核验相同 gatewayId/identity 后复用；通知设置和游标以同一网关、同一登录身份为键，切换派生 Cookie 不建立新的通知基线。旧版按地址保存的提醒开关在当前地址首次认证后迁移；旧游标不迁移，升级后第一次接收只建立基线。异步通知路由重绑同样核对新地址的原生认证，身份变化不得继承。

普通下载每次请求最多 1 MiB 范围，临时块在验证状态码、Content-Range、长度、强 ETag 和凭据后才追加。私有文件与原子 checkpoint 保存已验证进度，不保存 Cookie 或云回环 grant。暂停、后台或断网保留完整分块；进程重启后显式继续并重新核验原账号。云下载使用稳定档案地址查找本次能力，不复用旧回环授权。200 仅允许首次请求，兼容旧网关完整流式下载；续传得到 200、文件变动或长度异常不得拼接。无强 ETag 的完整文件可保存，但中断后须从头。每次一个任务，总量上限 1 GiB。

应用更新沿用 Android 的手动检查、稳定/预览版本选择及显式确认原则，安装交接使用 `AppGalleryKit.updateManager` 当前应用上下文。系统负责匹配应用身份、签名、下载和安装，不调用 system-only BundleInstaller，不将“弹框成功”表示为“安装完成”。这与 Android 的 GitHub APK/网关代下载不是同一分发后端；未签名 Test 和尚未配置应用市场分发的应用不能完成真实升级。

## Alternatives considered

- 重载到另一地址实现最少，但会打断正在阅读的聊天和草稿；复用既有网页传输层保留页面状态。
- 将目录所有地址直接合并可快速聚合，但目录只提供候选，不能替代实际绑定证明。
- 接收响应时直接追加节省临时空间，却可能把 401、变动文件或错误范围写进已有文件；先验证临时块再提交。
- 复用 Android 的 GitHub APK 下载与任意 HAP 安装入口可保持相似界面，但产物格式、签名和权限不同；使用公开系统升级入口，缺分发条件明确列为待验收。

## Consequences

本项在独立 `try2love/mobile-parity-0602` 工作树实现，只更新鸿蒙服务、页面与相关测试/文档。Android、共享换线 JS、iOS、正式版及 UI 检出均不修改。0604 Test 继续使用 `io.github.try2love.codexbridge.harmony.reviewtest`，构建号 121，不更改源码默认实验身份。

Node 测试执行生产服务、真实临时下载文件及既有 SQLite 档案；平台 I/O 使用替身。覆盖候选证明失败、外来 Cookie、禁用路线、并发上限、手动策略、过期回调、通知游标连续、续传/重启、文件变更、身份变化和升级确认。API 21 编译通过；实际 ArkWeb 弹窗/跨 origin 消息、Wi-Fi/5G、系统 Cookie、文件选择器与系统升级仍须签名设备验收。

检索结果：[鸿蒙原生桥与离线归档](2026-11-24-harmony-native-offline.md) 部分重叠，本篇替代其未实现清单中的三项；[网关多信道](../architecture/2026-11-02-mobile-gateway-channels.md) 提供原有跨地址安全契约；[Android 网关协助更新](2026-10-12-gateway-assisted-android-update.md) 是不同分发后端，原结论保留；[完整历史传输](2026-11-23-history-transfer-from-22bce.md) 讨论其他任务格式，不改其实现。无需要废弃的同题提案。
