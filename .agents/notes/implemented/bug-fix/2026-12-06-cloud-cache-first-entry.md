# Agent Note: 云工作台先显示本机缓存并在后台连接

Status: implemented

## Problem

云工作台的页面与回环监听器已经先于业务连接返回，但共享入口等待实时 `/api/auth` 才显示界面。列表快照仍在按回环端口隔离的 localStorage，标识又取自临时业务会话。重新进入或重建云连接会同时失去这两个维度的缓存命中，因此先显示整页连接状态，连接后还要等待列表读取。

## Decision

云 Codex 和其他桌面 Agent 的列表快照使用已有的设备本地 Store。Store 的目录继续绑定云配置、网关 ID 和桌面公钥；前端列表键采用已验证 sessionSync.identity，桌面列表主机键采用 sessionSync.gatewayId。自部署与普通网页沿用原认证会话缓存规则。原有数量和容量限制保留，只扩展限定的列表键和显示元数据键；CSRF、登录状态、密码和页面 grant 不写入显示元数据。

Android 云入口在真实鉴权并行进行时尝试本地只读预览。原生档案 worker 的页面校验必须回到 UI 线程执行：当前页面的 guard 会调用 WebView.getUrl，不能直接在档案线程里求值。使用有界 FutureTask 保留页面代次、URL、前台与 grant 校验，HTTP 和 SQLite 仍留在 worker；结果投递时仍检查当前页面。原生必须确认当前主框架绑定、页面代次、前台状态、有效 cloud grant、精确 archiveOrigin、相同账号 scope，以及档案状态仍为 valid。preview 仅允许列表、会话记录和已有附件读取；它不建立 local.account，不调用在线认证，不开放 merge、composer、历史下载或业务写入。已知过期、退出、撤销与身份不匹配均拒绝。未知的远端状态不被缓存伪装为当前授权。

页面复用共享只读阅读界面，保留已有列表及已缓存内容，同时在列表中给出连接状态。初次在线认证保留现有 30 秒启动预算，预览显示不取消真实连接。连接成功后使用真实 CSRF、权限和最新导航位置进入在线页面；失败时保留缓存并沿用热离线恢复。晚到的本地结果不能覆盖已认证页面，权限拒绝清除列表与预览。预览列表不会覆盖最后一次在线快照，发送、审批等业务写入始终等待当前认证。

iOS 的 previewAccount 保留平台原有 cloud gateway 摘要，鸿蒙 CloudScope 以稳定 archiveOrigin 和真实 gatewayId 计算隔离键。两端仅对当前主框架、有效页面 grant、同一账号的 valid 档案开放 list/session/transferAttachment 预览；页面认证成功前不建立在线 local.account。共享 startCloud 识别三端原生 UA，连接成功后仍使用最新导航位置。

## Alternatives considered

只改列表存储和缓存键，改动较小，但仍要等云鉴权才看见缓存，不能解决整页“连接中”。直接把缓存认证结果当作在线权限可复用入口，却会混淆历史内容与当前授权，因此不保存或重放认证。切到独立离线 WebView 可复用原生入口，但会产生第二套页面和导航交接，且只能显示已存档的会话子集；当前方案复用同一共享工作台并合并其已保存列表。

## Existing notes

- [按主机渐进列表](2026-10-16-codex-list-first-paint.md)：部分重叠，仅原生云入口的鉴权前展示与稳定缓存键由本篇替代；普通网页的认证后缓存规则保留。
- [跨信道历史缓存](2026-11-17-cross-route-history-cache.md)：部分重叠，继续保留身份和 Agent 隔离；云服务不加入自部署自动信道选择。
- [原生云入口](../feature/2026-11-30-native-cloud-entry-restoration.md)：部分重叠，沿用独立云凭据、页面 grant 和原生档案作用域。
- [云通知与切网恢复](2026-12-05-cloud-notification-and-network-recovery.md)：部分重叠，保留其通知与业务分离及切网取消策略，本篇只改变本地缓存展示。
- [按消息读取原生历史](../architecture/2026-11-23-message-level-native-history.md)：部分重叠，复用分页读取和只读渲染。检索到的共享桌面运行时提案、云入口退役 rejected 记录不涉及本次缓存展示，不更改。

## Verification

Node 回归执行生产 host、列表、热离线和只读阅读代码，覆盖跨回环端口快照、稳定身份、真实鉴权未返回时读取缓存、旧本地回调晚到、连接失败保留预览、禁止业务写入和认证信息不落盘。相关共享页面 67 项通过。Rust 27 项通过，覆盖新列表键持久化、账号与公钥隔离，以及已有切网取消、单握手和未知写入不重放行为。

Android Java 夹具执行生产 previewAccount 和 action 限制，覆盖当前页面、关闭 grant、后台、撤销/过期、不同账号与禁止写入。Chrome 窄屏使用真实共享页面和延迟认证响应检查缓存列表、打开已缓存聊天、连接成功刷新及拒绝关闭。模拟的 native archive 仅代替设备存储，不代表实体手机性能；Android 最终构建仍使用完整生产 Java 和 Rust 云库。

0601 的浏览器夹具未覆盖 Android WebView 的线程约束。0602 在保留的 API 35 模拟器上使用独立 cachefixture 包、真实 MainActivity/OfflineBridge/WebView 与合成回环 HTTP 服务复现：previewAccount 在后台执行页面 guard，触发 WebView.checkThread → getUrl 异常；authorizeCloud 也存在同一调用。修复后同一夹具通过 worker 校验、原生 preview 消息返回及在线档案绑定检查。新增脚本在安装前核对 APK 包名，仅操作独立夹具数据。生产脚本与真实 MessageChannel 的握手测试也通过；共五项浏览器缓存入口测试通过。

iOS Swift 夹具与鸿蒙真实 SQLite 夹具覆盖新预览准入、错误账号及只读限制，共享 Node 测试覆盖 iOS/Harmony 缓存先显示和在线切换。两端原生 Test 编译通过；实体设备首屏耗时与锁屏行为未验证。

### 2026-12-12 连接状态调查

用户反馈 iPhone 工作台持续显示“正在连接… · 只读”，同一电脑的云账号网页可用。该文案由 `web/shell/app.js` 中的 `labelOfflineLists` 根据 `BridgeHotOffline.cloudPreview` 生成，表示正在展示鉴权前的本机缓存；列表出现不能证明实时连接已经建立。云账号网页使用独立的 `bridge.web.v1` 作用域，原生手机使用 `bridge.mobile.v1` 和 Noise，因此网页成功不能替代手机链路验收。

本轮以本机当前运行网关的私有管理接口读取状态和设备目录：网关在线、网页访问开启，iPhone 的 `allowed`、`trusted`、`proof_verified` 均为 true，`device_revoked` 为 false，设备目录的 `online` 为 false。该在线字段依据近期设备活动，不是截图时刻的完整连接跟踪，也不能单独定位 TLS、VNT 或 Noise 的失败阶段。公开能力接口同时声明 VNT 与网页访问可用。用户确认 App 为 2.2.3；对应正式包未启用 `BridgeTestDiagnostics`，设置页没有测试包专用的“复制云连接诊断”，因此不能把该入口当作正式包排查步骤。

服务器 SSH 已恢复，通过 Xterminal 读取目标绑定与会话状态：绑定 active、权限未撤销，账号权益和手机会话尚未过期。2026-12-13 云服务端已部署常开访问日志和按绑定关联的传输阶段日志，覆盖 Nginx、后端、VNTS 与数据库，归档七天或总预算 5 GB。目标电脑端在 25 ms 内完成鉴权、注册并进入转发。08:26–08:28（UTC+8）手机再次打开时十四次鉴权和 VNT 注册均通过，出现业务数据后反复断开；十一组通知关闭先于业务关闭约 200 ms，匹配客户端网络回调的重置路径。具体现场证据和网络路径比较修复见[云通知与切网恢复](2026-12-05-cloud-notification-and-network-recovery.md)。这些连接不能证明 `/api/auth` 的完整响应已被页面消费，也不能将其他绑定的 403 归因给此手机。

当前源码存在已复现的错误呈现缺口：`startCloud` 捕获初次在线鉴权失败后，只要已有预览就安排八秒重试并返回；`reconnect` 也吞掉错误，保留 `visit.preview`。因此连接失败仍显示“正在连接”，没有区分初次等待、失败重试和离线缓存。原生代理的权限拒绝若仅返回 HTTP 403 与 `error`、未携带页面识别的 `authStatus`，同样落入此分支；这与本篇拒绝后清理预览的预期有缺口。本次网络恢复修复不改变该页面行为，也不据模拟的 403 推断用户手机被拒绝。

`node --test mobile/tests/cloud-list-cache.test.cjs` 的既有九项全部通过，但未断言失败后的文案及错误可见性。隔离复现复用生产 `api`、`offline-reader` 与 `hot-offline`，分别注入 503 和无 `authStatus` 的 403：每组初次失败加五次重试，虚拟推进四十秒后仍为 `cloudPreview=true` 和只读；下一次鉴权改为 200 后，两组均能退出预览并恢复在线状态。原生缓存和 HTTP 响应为合成数据，未访问真实账号或手机。复现脚本及结果保存在本机忽略目录 `.tmp/cloud-connecting-investigation-20261212/`，不作为真机根因证明。云端部署不会热更新已安装 iOS 包内的页面与 Rust 云库；网络回调修复已构建为 2.2.3/build 145 未签名 IPA，通过原生回归及 Xcode 构建，仍需安装后对照常开云日志验收持续连接。

## Consequences

升级后首次成功进入为新列表缓存建立作用域；之后重新进入可在连接期间先读上次列表。0601 的线程异常可能导致原生档案从未绑定，因此升级 0602 后必须先成功在线进入一次，原有列表显示元数据不能替代原生档案准入。没有缓存的电脑仍按首次连接流程等待。首次预览依赖本机已有且未锁定的档案；iOS 和鸿蒙入口沿用同等只读准入，不把档案显示变成在线授权。缓存可能落后于实时内容，实时发送和审批只在验证成功后恢复。云端协议、通知订阅、桌面 gateway 与 VNT 重试策略不变；Android 新 Test 可配合现有桌面 0506。真实 5G、网络切换及锁屏通知仍由用户无 USB 实测确认。
