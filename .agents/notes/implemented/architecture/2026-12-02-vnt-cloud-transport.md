# Agent Note: VNT 应用通道统一云传输

Status: implemented

[Rust 网关迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)保留本篇的传输归属和授权边界。

当前 Tauri 桌面仅作本机命令宿主，不承载本篇旧桌面流程所需的 Gateway；相关迁移边界见[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)。Linux `bridge-cli` 是唯一 Gateway 服务入口，生命周期见[CLI 无套接字服务控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)。本篇的既有云传输协议与移动端授权保持独立，不构成 Rust/Tauri 桌面云接入已迁移的证明。

## Problem

EasyTier 仅承担手机直连，Bridge 业务中继与网页代理分别维护传输。用户要求直连、中继及云网页全部替换，并计划以后把 vnt-remote 内嵌到 Bridge。继续维护多套数据通道会重复连接生命周期、流量统计和失败恢复，也容易让传输就绪被误报成直连成功。

## Decision

[Linux CLI 云账号](2026-12-31-rust-linux-cloud-web.md)在发行包内附带对应架构的 VNT 助手、摘要、许可证和源码。助手按一次授权启动，网页回环监听只接受本次作用域及代次，设备控制连接与浏览器身份分开验证。

共享 `bridge-vnt` 以官方 `vnt-remote@aaf23b965f07b89e1c6a6a5948ea271490f57126/vendor/vnt-core` 为基础，使用 VNTS v2.0.9。桌面 `native/bridge-vnt` 持有唯一源码，App 与云端 `third_party/bridge-vnt/source.json` 保存逐文件 SHA-256；`scripts/sync-vnt.py --check` 拒绝源码或清单漂移。窄补丁提供完整 WSS 路径、敏感认证头、平台证书验证、显式 Rustls provider、实际路径计数和由 Bridge 分配的节点身份；上游原始文件摘要与两种 VNTS 二进制摘要保存在 `upstream.json`。

核心只提供固定 Bridge 服务的可靠流、数据报接口、实际路径与流量统计和关闭操作。它不创建虚拟网卡、不修改系统路由、不开放通用本机端口代理。`bridge.mobile.v1` 与 `bridge.web.v1` 分别处理手机和网页；`bridge.remote-desktop.v1` 默认拒绝，数据报的业务授权也默认拒绝。画面、键鼠、音频、解码及其权限不属于本次实现。

### 身份与协议

能力接口声明 `transport.protocol=vnt-v1`、`transport.control=bridge-control-v1` 和网页支持。新业务不再经 Bridge 控制连接转发，也不先建立旧中继再升级 P2P。原业务 WebSocket 与 P2P bootstrap 入口返回 `426 protocol_upgrade_required`；无运行期双栈。

每个手机绑定、每个浏览器登录会话与桌面的组合使用独立 VNT 分组。经过设备认证的传输接口返回作用域、代次、角色、指定对端和连接配置。`transport_scopes` 用现有数据密钥加密保存组密钥，服务重启可恢复。配对身份、账号、绑定、Noise 密钥和桌面开关继续沿用；代次变化会产生新的组，旧结果不能授权新连接。

待批准作用域只允许既有 Noise 配对流程；有效绑定仍须匹配桌面本地 pin 后才能发业务请求。每条新业务连接重新在线核验当前权限。手机 Noise KK、请求流控、取消、背压和未知写入不重放继续运行在 VNT 可靠流上。网页路径为浏览器 HTTPS → Bridge 网页服务 → 云端 VNT → 桌面，沿用原网页协议、Cookie、CSRF、桌面网页开关和内部会话，云端仍可见网页业务明文。

公网只使用既有 HTTPS 443。认证 `/v1/transport/connect` 在连接固定内部 VNTS 前检查设备、作用域、代次和角色，并校验注册组、节点、连接 ID；后续包也限制类型、来源和目的节点。保留并发、帧大小、速率及读写超时。凭据经认证头、私有 stdin 或受保护的接口传递，不放在 URL、命令行或日志。生产 WSS 使用平台证书验证；回环测试 helper 的证书固定能力只在 `test-fixture` 特性启用，不随正式包构建。

### 生命周期与统计

[控制心跳与慢操作隔离](../bug-fix/2026-12-08-cloud-control-heartbeat-recovery.md)补充单读任务、有界顺序工作队列及连接结束后的任务取消，防止恢复和传输准备阻塞协议心跳。

控制 WebSocket 只承载目录、权限和 `transport_ready` 通知；事件订阅继续使用，不恢复高频目录轮询。手机已建立直连在云暂时失联时继续工作；收到当前身份的明确拒绝、退出或本地关闭时取消对应会话。离线期间不能保证远程撤销的固定时限，新连接也不能用旧校验结果授权。

网页可靠流结束或当前网页会话关闭后，桌面回收其 helper、私有监听和内部授权。准备后 60 秒内未建立业务连接的作用域同样回收；每桌面最多保留 64 个网页作用域。重新访问须由云端通知并重新核验，不能把旧进程仍存活当作可复用授权。收尾检查发现退出后的 helper 会继续驻留，这一清理规则及真实子进程／监听器回归补足了该缺口。

状态来自实际 VNT 路由与传输计数，分别报告直连和 VNTS 中继。helper 启动不表示对端已连接。桌面统计变动会刷新状态文件，同时保留当前控制连接的健康状态；退役作用域不能覆盖新代次，EOF 标记断开。

### 数据迁移与部署

迁移 008 只增加作用域表、索引和独立 `transport_schema_migrations` 标记，避免旧程序把新增标记误判为未知主迁移。备份库恢复后分别验证新迁移与旧镜像启动。迁移后的数据库继续保留新数据；旧版本启动演练只记录迁移兼容性。用户随后取消旧产物保留，当前清理决定见[EasyTier 退役与源码提交](../simplification/2026-12-03-easytier-retirement-and-publication.md)。

三仓原有未提交工作保存在各自 `.tmp/vnt-migration-20261202/baseline/`；候选分别从实际已部署云源码、已安装 Local 和已验证模拟器基线增量生成。安装沿用产品身份、Local signer、资料目录及模拟器容器，不卸载、不重建账号。此次不公开发布版本，不构建或安装 Android，也不默认转远程构建；源码按用户要求提交到三个仓库的 main，桌面更新既有 PR #132。

## Existing decisions reviewed

- [原 EasyTier/P2P](2026-11-06-easytier-p2p.md)：取代 EasyTier 和双传输决定，保留身份、在线建连、云离线延迟撤销与未知写入理由。
- [持久中继](2026-11-05-persistent-relay-v2.md)：取代云业务承载，保留 Noise、流控、取消和授权边界。
- [网页代理](../feature/2026-11-07-cloud-web-proxy.md)：取代云到桌面的旧 WebSocket 承载；网页来源、权限、CSRF、资源命名空间与会话隔离继续有效。
- [云更新订阅](2026-11-29-cloud-update-subscriptions.md)与[桌面事件总线](2026-11-30-desktop-event-bus.md)：继续提供失效通知和共享采集；VNT 不重启高频目录轮询。
- [共享中继与云 HTTP 分工](2026-11-14-shared-relay-cloud-framing.md)：云业务改用 VNT，通用 HTTP framing 与权限分工保持；独立的上游共享中继功能不作为云业务回退。
- [Test 云网络集成](../feature/2026-11-30-test-cloud-network-integration.md)：保留原合并、草稿和重启理由；原 EasyTier 资源要求由本篇替换。
- [Local 签名](../process/2026-11-14-local-macos-signing.md)：沿用 Local 身份、原 signer、资料保全和回退要求。

上述记录均为部分取代或保留历史验证，不归档。其他检索命中属于历史发布、许可或平台构建证据，不代表当前仍使用旧传输；没有被本篇完全吸收的记录或需拒绝的同义提案。

## Implementation in this repository

`cloud_transport.py` 维护每绑定 helper 与固定 Noise 入口，`cloud_connector.py` 维护控制事件、配对和本地授权，`cloud_session.py` 继续承担有界请求流。`cloud_web.py` 使用独立网页 scope，不接收对端任意本机目的地址。`scripts/build-vnt.py` 打包核心、锁文件、源码归档与许可，替代原 EasyTier 构建、补丁和资源；App 与云端同步脚本只接受已知快照增量。

## Alternatives considered

- VNT 通用组网核心的网络能力完整，可复用成熟虚拟网络工具，但无网卡模式仍包含本机端口代理；官方远程应用核心直接提供流和数据报，更符合固定入口隔离及未来内嵌需求。
- 保留 Bridge 业务中继能够缩小改动及切换范围，但不能满足手机直连、失败中继与网页统一使用 VNT 的选择，也继续维护两套故障恢复和计数。
- 双栈便于滚动升级，但用户接受三端同步升级；切换阶段曾保留旧产物，验收后依用户要求删除；不保留兼容协议或旧业务回退。

## Testing

固定核心与 VNTS 的真实夹具覆盖直连、强制中继、20 MiB、并发、取消、背压、错误密钥及证书拒绝。同一已建立可靠流经 VNTS → 直连 → 物理直连 socket 断开 → VNTS 的双向切换通过，不重建应用端点。三端真实 Go/PostgreSQL/Python/VNTS/Rust 夹具分别以直连和中继完成配对、20 MiB、并发、取消、未知写入只执行一次、断云后直连存活和恢复撤销。

Rust App 120 项通过、1 项 opt-in 忽略；该 opt-in 全链路另以直连和中继执行。Go/PostgreSQL race 日志 `go-full-race.jsonl` 中 171 个测试通过、无失败或跳过，`go vet` 通过。桌面云回归在网页清理修复后 153 项通过，其中三项验证真实子进程通过 stdin EOF 退出及私有监听关闭。模块边界保持 22 条原有例外。候选 Flutter 定向 27 项通过、1 项跳过；宽套件另有布局、golden 和源码失败，未宣称全绿。

网页回收修复后的 Chromium/WebKit 宽窄共 8 项全部通过（桌面 `browser-web-retirement-final.log`），覆盖登录、管理面板、静态资源、预览、电脑隔离、返回目录与退出。先前 WebKit 的两项失败来自离开旧电脑时取消旧事件请求；断言只豁免明确导航窗口和精确旧 URL，当前页面的错误仍会失败。20 MiB 文件、SSE、CSRF、撤销和未知写入由协议与跨端夹具验证，生产没有发送模型消息或执行文件写入。

2026-12-03 正式云经已配置 SSH MCP 切换为 `bridge-server:vnt-preflight-20261203` 与 `bridge-vnts:2.0.9-bridge-20261203`；公网声明新协议，旧入口拒绝升级，数据库与 HTTPS 实例保留。旧 EasyTier 容器先停止，随后按用户要求删除容器、旧镜像及本轮回退包；停机后正式网页会话列表及桌面资源仍返回 200。一次受控资源读取期间 VNTS 收／发计数增加 266073／262317，旧 EasyTier 两方向均未增加；计数含压缩和协议开销，不能当作业务正文等量。

Local 2.2.2 原位安装保留两条配对、账号、网页开关及配置；真实统计显示 VNTS 中继，未误报直连。Bridge Parity iPhone 上覆盖安装 `dev.waken.bridgeMobile 0.3.1+4`，签名与存储身份相同，启动前 10 个资料文件保留，六项包内摘要匹配；现场完成云电脑目录、会话列表及历史聊天读取。完整交付摘要与证据保存在各仓 `.tmp/vnt-migration-20261202/`，安装包内源码摘要与后续仅测试／格式／文档变动的源码摘要分别记录。

## Consequences

手机、桌面和云网页共用一套自适应传输与可核对的流量来源，授权仍由 Bridge 持有。代价是同步升级和每作用域核心／helper 的资源开销；64 个本机网页作用域及服务器连接预算是现有边界，后续容量调整须以测量为依据。旧手机或其他桌面必须安装新版才能恢复云连接。

本次交付的是远程桌面所需传输接口，不能声称已有远程桌面功能。公网现场验证为 VNTS 中继，强制直连和路径切换来自隔离夹具；模拟器不能证明真机跨 NAT 网络、蜂窝网络或 Android 包可用。真实历史聊天的恢复请求返回 409，保留“结果待核对”且不自动重放；本次只把历史读取计为成功。现有 HTML 的网页安装清单请求还出现 401（与更新前 HTML 字节一致），不计为已验证的 PWA 安装。Flutter 宽套件与上述业务／安装入口限制仍须分别处理。

上游新增原生手机云核心复用同一 VNT 实现，保持固定服务、当前身份与代次核验；整合及验证见 [v2.2.3-preview.1 合并](../process/2026-12-03-upstream-v2.2.3-preview1-integration.md)。

[云通知和打洞预算](2026-12-05-cloud-notifications-and-vnt-probe-budget.md)收窄主动探测的生命周期，并为控制连接增加定型通知请求。VNT 仍承载手机和网页的业务流；云通知走独立 HTTPS 通道。

当前手机业务的时序见 [VNT 打洞退避](2026-12-05-vnt-probe-backoff.md)；不重建可靠流即可从中继尝试直连。
