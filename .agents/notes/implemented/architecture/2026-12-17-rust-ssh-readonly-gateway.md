# Agent Note: Rust Gateway 受管 SSH 主机只读会话路由

Status: implemented

本篇的 Windows Tauri Gateway composition、helper 注入及 SSH HTTP 路由是早期同进程 Gateway 预览实现；当前 Tauri 桌面仅作本机命令宿主，不提供这些 Gateway 路由。Linux `bridge-cli` 是唯一服务入口，但其 SSH helper factory/路由仍需单独接线与验收；详见[当前桌面宿主决定](2026-12-20-rust-desktop-command-host.md)。本篇契约、fixture 与远端 helper 直连证据不代表当前 Windows Tauri/CLI 产品路由已具备。

## Problem

Rust 已能发现 Codex App 保存的受管 SSH HostId，`bridge-remote` 也提供会话列表、历史页和详情协议，但 Gateway 没有调用 helper，导致网页选中已登记远端时仍返回 501。把 HostId 当成本机 thread ID 或接受页面传入 alias 会把相同 UUID 混到错误主机，并开放任意 SSH 目标。

## Decision

`bridge-app` 分别定义会话历史读取 `Library`、原生目录 `ModelCatalogReader`、只读状态观察 `SessionObserver`、发现诊断 `DiscoveryDiagnosticsReader` 与组合型只读远端 `RemoteLibrary` 契约；目录、诊断和 observation 能力不塞入通用会话历史接口。`RemoteLibraryFactory` 端口由 `bridge-transport` 的 manifest 校验 `SshRemoteLibraryFactory` 实现；Windows Tauri 在 composition root 从自身资源目录加载随安装包提供的 Linux x64 `bridge-remote` 与 sidecar manifest，并注入 Gateway。加载器拒绝链接目录、链接文件、额外 manifest 字段、非 Linux x64 目标、不安全版本、异常大小及 SHA-256 不匹配。Gateway 只持有抽象 factory；构造远端 library 时，必须从当前 `CODEX_HOME` 的权威 HostId 登记重新取得唯一 alias，不能接收请求中的 SSH alias。`bridge-gateway` 不反向依赖 transport adapter。

读取 API 支持已登记目标的会话列表、最近历史、`timeline`/`conversation`/`changes`、历史轮询、rollout 续页、正文详情、模型目录、只读 observe、会话发现诊断与 SSE 状态快照。每条会话及 observation 都保留 HostId；项目 key 也以 HostId 为命名空间。observe 只读取已运行 Codex socket 的 loaded 状态及线程来源/provider/cwd/status 白名单，不读取 turns，不启动或恢复线程；远端响应强制 `ownerVerified:false`、省略 helper 内短命 `proxyGeneration`，并附带所有写能力为 false 的 access。`GET /api/sessions/diagnostics` 保持本机+已登记 SSH 汇总；远端仅按 HostId 找到的 alias 路由，输出 `remote-N` 匿名标签和计数/schema/target 可读性，不包含路径、alias、会话正文或 UUID。目标 rollout 独立执行只读 SQLite 聚合，canonicalize 并限制到 Codex home 下的 sessions 目录，只读取一个字节；单个 SSH/store 失败只影响对应主机。已登记 HostId 到 alias 的映射只来自当前 `CODEX_HOME`；失败时绝不以本机同 UUID 会话回退。会话操作能力保持只读。事件订阅首帧立即读取历史，此后每 4 秒按当前 HostId 重新解析保存的 SSH alias 并拉取只读历史，仅当状态摘要变化时推送 `state`；登录失效时发出 `logout`，客户端断开或网关关闭时取消轮询。每次读取单独取得并释放共享 4 槽 semaphore，不让长连接占住远端读取名额。该 SSE 是历史快照轮询，不是原生 Codex 事件流；原生远端通知、写操作、创建、模型设置、审批、停止与重连继续关闭。模型目录读取只允许 `kind=models`，经版本 4 类型化 stdio 调用目标 Codex 原生 `config/read` 与分页 `model/list`，保留当前 provider 及 Unicode 路由 ID，不读取认证文件、不切换账号或 provider。

每个 `Remote` SSH invocation 使用禁用转发、multiplexing、agent forwarding 和 host key learning 的参数，并要求 `StrictHostKeyChecking=yes`。同一 SSH channel 先校验 helper 的 Hello 平台、架构和版本，再发送一个类型化读取请求。帧版本现为 4，包含 Observe 和 DiscoveryDiagnostics；helper 只接收和发送严格类型化 DTO，不序列化 `LoadedThreadObservation`、owner identity、路径或原生 thread JSON，且拒绝版本 1/2/3 帧，不保留旧 helper 兼容分支。目标 helper 从版本与摘要目录读取 HMAC 游标密钥；缓存目录身份必须精确匹配 helper 自身版本及 64 位小写摘要。v4 新摘要目录不会自动部署到远端，且新游标命名空间不再验证旧版本缓存中的分页 cursor。

本切片只调用已存在且摘要匹配的目标 helper。安装包首次部署、升级确认、来源签名认证、版本回滚界面尚未实现；helper 缺失或目标未安装该版本时读取失败关闭。此处的真实烟测由用户授权测试主机、临时放入经过 SHA-256 核验的版本缓存并在结束后清理，不构成产品级自动部署流程。

## Existing decisions reviewed

- [受管 SSH HostId 登记](2026-12-17-rust-managed-ssh-host-registry.md)：保持 SQLite 权威登记、HostId allowlist 与 alias 不出 API；本篇接入该登记的只读路由，不改变创建/写入边界。
- [SSH helper 版本化调用与启动核验](2026-12-17-rust-ssh-helper-versioned-invocation.md)：沿用 OpenSSH host key 和关闭转发规则，新增包内 artifact 摘要验证及 Gateway 的 `Library` factory。
- [Rust Codex 原生模型目录只读兼容](2026-12-17-rust-codex-native-model-catalog.md)：复用目标 home 的有效 profile/provider 和原生模型目录规则；本篇只增加已登记 SSH host-scoped 只读路由，不引入账号或配置写入。
- [Codex rollout 历史续页](2026-12-17-rust-codex-rollout-history-pages.md)：跨进程游标仍使用目标用户 helper 私有目录；本篇把 List、HistoryPage、HistoryDetail 接入 host-scoped API。
- [总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：首轮 SSH/WSL、确认部署、完整 Codex 控制仍是最终要求；只读 Gateway 路由并不代表远端能力迁移完成。
- [Windows Rust 预览](../../../../docs/windows-rust.md)：旧预览日志与真实安装验收保持独立，不以编译或本次临时 Gateway 代替已安装 Tauri 验收。

## Alternatives considered

继续让所有远端请求保持 501 可以避免网络路径风险，但会使已经校验的 helper 协议长期无法进入产品；因此仅对包内摘要匹配、已安装的 helper 开放严格只读读取。接收浏览器提供的 alias 能少解析一次本机 SQLite，却会绕过 HostId allowlist 和目标身份隔离，故拒绝。远端读取失败时回退本机同 UUID 数据可提高表面成功率，但会呈现另一个主机的会话，故禁止。自动把包内 helper 上传到 SSH 主机能减少首次使用步骤，但缺少用户确认与可信发布来源闭环，故本篇不自动部署；该流程须单独实现。

## Testing

测试覆盖 v4 typed Observe 与 DiscoveryDiagnostics、错误 thread/owner/path/计数/失败类别拒绝及 v1/v2/v3 帧拒绝；Codex 临时 SQLite fixture 验证诊断 schema 变体、来源和目标可读性，Gateway 路由测试覆盖 HostId 到保存 alias、匿名标签、局部 SSH/store 故障、有界并发与无本机回退。SSE 测试覆盖首帧与状态变化、每轮 alias 重解析、登录失效通知及客户端断开停止轮询。WSL ext4 workspace 测试为 198 项通过、1 项忽略；这是 fixture/构建证据。历史实机证据包括旧版 Windows Gateway 列表/历史与 2026-12-17 v2 helper 列表/Magpie 目录 smoke；2026-12-18 又以当前 Windows 包同 SHA 的 v4 helper 在授权主机只读读取 Magpie 目录，返回 22 模型且当前模型匹配，细节见[v4 helper smoke](../process/2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)。这是 helper 直连证据，不是 SSH Gateway HTTP/HostId 或已安装 Tauri 验收；v4 diagnostics、真实 Gateway 路由、远端写入和首次部署/升级仍未验收。

## Consequences

携带匹配版本 v4 Linux x64 helper 的早期 Windows Tauri Gateway 预览可通过当时的 Web API 只读展示受管 SSH 主机的会话、历史、模型目录、已加载状态、来源/schema/目标可读性诊断及轮询式 SSE 历史快照；主机身份和项目 key 不再与本机混淆，helper/网络失败不会显示错误主机数据。这是历史桌面 Gateway 架构，不是当前 Tauri 能力。observe 和 diagnostics 只返回白名单信息，不含消息正文或可复用的 proxy generation；诊断另不含路径、SSH alias、HostId 或目标 thread UUID；远端写操作始终关闭。每个 SSH 读取会新建受限进程并先交换 Hello；SSE 每 4 秒重新执行只读读取，仅在快照变化时发送，并在认证失效、浏览器断开或网关关闭后停止。v4 helper 已在授权主机直接完成 Magpie 模型目录只读 smoke；当前 Tauri 不承载 Gateway，Linux CLI 的 SSH Gateway HTTP/HostId 路由及 v4 diagnostics 尚未接线或实机验证。原生实时通知、写控制、创建、模型设置、审批、停止、重连、helper 产品级首次部署/升级、WSL 与其他 OS desktop/CLI 接线仍待完成。
