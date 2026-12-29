# Agent Note: Rust Codex 被动运行时观察

Status: implemented

## Problem

Rust 预览此前只读 Codex SQLite 索引与 JSONL 历史，无法区分“磁盘上有线程”和“所选原生运行时当前已加载线程”。复用旧 Python 控制器会引入运行时和状态所有权耦合；直接连接默认入口则可能意外启动 daemon 或恢复会话。

## Decision

`bridge-codex` 通过 `LocalRuntime` 只发现本地 CLI 与其选定 Codex home 下已有的 app-server 控制套接字。它仅运行 `codex app-server proxy --sock <existing absolute socket>`，并在子进程环境显式设置 `CODEX_HOME` 为该 home；核验 `initialize.codexHome` 与预期 home 完全一致。缺少 socket、身份不符或握手失败均拒绝连接，不调用 daemon start。代理环境与 CC Switch/Magpie 兼容性的范围见[Rust Codex 代理绑定显式数据目录](2026-12-17-rust-codex-selected-home-proxy.md)。

`read_loaded_thread` 在现有连接上先用 `thread/loaded/list` 有界分页确认线程已加载。仅已加载的线程才执行定向 `thread/read`，并使用 `includeTurns:false`，不读取消息正文。分页限制为 200 项、最多 64 页、游标最多 4096 字节，拒绝重复游标、非法 ID、过大页及超页。读取后将 SQLite 保留的来源/provider/cwd 与原生回包 thread ID/provider/规范 cwd 对照；观察允许 Desktop、CLI 和 IDE 来源，但 attach 仍只允许 CLI/IDE。未加载及读取期间卸载返回无值，不隐式 resume。一次只读操作结束后关闭 Bridge 自己的 proxy，不退出 daemon。

Windows x64 的 `bridge-platform` 只读取现有新版 `daemon.pid` 中的 PID 与 `processStartTime`，再经 AF_UNIX peer PID、同一进程句柄的 FILETIME、可执行映像、当前用户 SID 和套接字父目录身份核验原生 owner；旧 `app-server.pid` 不再作为连接或身份回退。该探测在启动 proxy 前及握手后各运行一次，要求 PID 记录与 owner generation 不变。只有此证明、初始化返回的版本信息和 CLI/IDE 线程来源/provider/cwd 全部有效时，观察结果才携带领域层 `CodexOwnerIdentity`；Desktop 只读观察即使共享同一 socket 也不构造可写 owner。认证观察响应增加 `ownerVerified` 布尔值，不泄露 PID、SID 或完整运行时路径。Linux 用原生 socket 对端、同用户、映像和进程代次核验。两端在握手后的同一代理连接调用 `server/diagnostics`，要求 `process.id` 等于握手前后两次探测确认的对端 PID。只读检查和实际代理使用不同连接，进程不一致时关闭代理。证据范围见[原 App 接入](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)。

经过网关认证的 `GET /api/sessions/{id}/observe` 为 Windows 预览提供只读核验入口；该 API 只返回已加载标记、来源、provider、cwd、状态和 proxy generation，不返回原始消息内容。无现有控制 socket 时直接返回 `runtimeNotRunning`，不执行 CLI 发现、不启动任何进程。

JSON-RPC transport 有独立 proxy generation、请求 ID 匹配、有界并发、超时/取消；写入后超时或断开统一视为结果未知，禁止自动重放。它以 fake subprocess 测试，不依赖真实 Codex。

## 当场审计

- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续约束三平台与远端助手目标。此实现只覆盖本机 Codex 的只读 app-server transport，不代表线程恢复或写入对等。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)继续要求以持久原生来源和 provider 认定线程身份；运行时加载列表只是允许读取的门，不代表 owner。
- [CLI 原生接入](../feature/2026-10-14-codex-cli-access.md)规定被动观察不启动 daemon，不 resume，也不改变原生 provider、cwd、模型或权限。
- 当前 Tauri 桌面仅作本机命令宿主，不运行 Gateway；Gateway-backed observation 仅适用于 Linux `bridge-cli` 服务入口。CLI 生命周期见[桌面退出与 Linux CLI 服务控制](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)和[Tauri 命令宿主决定](2026-12-20-rust-desktop-command-host.md)。原生 Codex daemon 不归 Bridge 网关启停所有。
- [显式恢复与纯文本发送](2026-12-16-rust-codex-explicit-resume-and-text-send.md)后续限定 Windows x64 的 owner-bound resume/write；只读 observation 的短命 `proxy_generation` 不授权后续写入。
- [Rust Codex 活动身份快照](../feature/2026-12-19-rust-codex-account-identity-snapshot.md)复用现存 Codex app-server socket 与选定 home，但只由 Tauri 主窗口 action 返回脱敏账号/profile 摘要，不读取或授权线程。
- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍将 macOS/Linux OS owner probe、其他 Codex 能力与远端助手列为后续工作。
- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)仅由显式恢复后的 live session 建立订阅，不改变普通 GET 与 `observe` 的被动只读语义。

## Alternatives considered

保持离线 SQLite/JSONL 只读最简单，但无法判断原生加载状态。被动读取时显式调用 daemon start 或 `thread/resume` 可以取得更多状态，却会从观察升级成有副作用的用户操作，并可能改变原会话生命周期。引入独立 Rust remote/helper 作为本机协议代理不增加能力，因此先直接以受限 Rust proxy 接入既有套接字。

## Testing

假子进程以合成 WebSocket 与 JSON-RPC 验证升级握手、客户端掩码帧、initialize/initialized、ping/pong、乱序请求应答、代际校验、发送前取消、超时后不重放、发送后取消和关闭唤醒。被动读取测试验证分页上限/重复游标、未加载线程不读取、只对目标 ID 读取、`includeTurns:false`、卸载竞态、线程 ID/provider/cwd 不匹配拒绝。定位器测试覆盖受管 daemon 包选择、忽略旧 standalone 包、断链符号链接、Windows AppX/版本缓存候选以及 Linux 桌面 launcher 候选。Windows AF_UNIX 路径规范化和长度限制由合成测试覆盖；Windows x64 MSVC 目标编译通过。网关生命周期 fixture 验证该路由必须认证，并在控制 socket 缺失时返回未运行状态。`bridge-remote` 与 `bridge-transport` 当前使用版本 5 typed stdio 协议，覆盖 Observe 白名单元数据、DiscoveryDiagnostics 脱敏计数/目标状态、强制远端 `ownerVerified:false`、省略短命 proxy generation、拒绝错误 thread 与旧版本 1/2/3/4 帧；跨 helper 进程稳定游标密钥只写入目标用户私有 helper 缓存、不写 Codex home。Linux x64 release helper 的历史续页与详情另在合成目标主机以隔离烟测验证。当前 Tauri HostId/SSH 接入与用户确认部署见[Tauri SSH helper 读取架构](2026-12-21-tauri-managed-ssh-helper.md)；授权主机目前缺少当前摘要 helper，仍未做 Tauri 真实远端部署验收。

这些测试只使用 fake subprocess、合成索引与临时目录；不连接真实 Codex，不操作已安装客户端或真实会话。Windows 探测目前仅做路径 fixture 测试与 MSVC 编译验证，没有在真实 Codex daemon 上运行。尚未实现 macOS/Linux daemon PID/创建时间/映像/用户身份/socket peer 探测、显式 resume、新建/发送/审批/停止、事件续传，以及 SSH/WSL 主机发现、helper 部署、Gateway 生产路由和会话接线。远端 Rust helper 当前只实现类型化 stdio 读取协议及合成测试，不表示生产 SSH/WSL 集成已经完成。

## Consequences

只读索引与 live loaded-state 检查仍分层：数据库来源决定线程来源/provider/cwd，daemon 状态只决定线程当前是否加载。Windows x64 CLI/IDE 观察在现有模型上附加已核验的 runtime owner 与 proxy generation；Desktop 可取得只读元数据但始终没有可写 owner，其他目标也不能把 `ownerVerified:false` 升级为写入能力。远端 SSH observe 与 discovery diagnostics 只返回分 host 白名单状态，诊断不含路径/会话正文；远端 helper 每请求重启，其 proxy generation 不跨调用稳定且永不作为 owner epoch。当前 v5 helper 不兼容 v1/v2/v3/v4。SQLite 回执随后扩展为完整 `CodexOwnerIdentity` 与操作绑定，并实现 Windows x64 live-session 适配器；详见[显式恢复与纯文本发送](2026-12-16-rust-codex-explicit-resume-and-text-send.md)、[SSH 只读 Gateway 路由](2026-12-17-rust-ssh-readonly-gateway.md)和[会话发现诊断](2026-12-18-rust-session-discovery-diagnostics.md)。迁移前预览回执保留原行，无法绑定完整 owner 的旧结果一律退化为 `Unknown` 且不能重放。新增写链路仅有合成测试和编译证据，没有真实 daemon/socket/session 联调。
