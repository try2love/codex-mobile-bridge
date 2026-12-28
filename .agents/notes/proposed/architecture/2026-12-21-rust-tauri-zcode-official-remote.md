# Agent Note: Rust/Tauri ZCode 官方远控迁移

Status: proposed

## Problem

Windows 桌面已有官方链接、隔离登录窗、显式连接和只读会话面板。官方服务互通、平台覆盖及旧消费者退役仍待验收。旧 Electron `OfficialRemote` 仍管理旧版官方链接、登录、Relay owner 和会话读取，Python `bridge/clients/zcode/official.py` 仍经旧本机 RPC 转发请求。该 Electron/Python 消费边必须经过功能对等迁移和验收后，才可退役旧 `local-service-host` 与桌面 Python runtime。

## Proposal

新增独立 `bridge-zcode` Rust crate，保存官方远控的链接类型、Relay protocol、连接 owner 与只读 workspace/session/history 适配；`bridge-desktop` 通过本进程内 typed API 使用它，不调用 Electron、Python、旧 Gateway 或 Bridge 管理 IPC。Tauri 命令只暴露精确 allowlist 的配置、显式登录/连接/断开和只读查询。任何创建、发送、审批、停止或未覆盖操作都明确失败关闭；断线、owner 更改和未知写入结果不得自动重放。

远控链接只接受 `https://zcode.z.ai/remote/v4`，只允许 `sid`、`mid`、`name`、`app_version` 且每个键最多一次；存储和回包中的凭据与链接分离。每次显式连接必须向官方服务取得新 terminal ticket，核验当前账号中唯一匹配的 SID/MID 和在线状态，再验证 Relay 的 SID、terminal owner、request ID、bootstrap、workspace-bridge 身份及 Agent V4 handshake。Relay epoch、设备 MID 与连接代次共同界定读取 owner；未核验或改变的身份不提升为可读会话。

官方登录由用户明确启动；JWT 不进入普通 renderer、网页事件、日志或远端手机协议。Windows Tauri 现使用独立 incognito WebView 和 remote-only completion capability，在精确官网登录页捕获经过格式核验的 localStorage session，并经 flow/link/file guard 写入当前用户 DPAPI；该入口没有接入外部 OAuth authorization-code callback/provider exchange，也不迁移旧凭据。macOS、Linux 与 Linux CLI 登录仍未实现。不得复制或解密 ZCode 原 App 的登录凭据；迁移旧 Bridge 凭据也不得未经身份和密文验证直接信任。

Tauri 首批业务面只读查询已核验 owner 的 workspace、session 与 history。普通本机 ZCode private-pipe 是另一条 provider 路径，不与官方 Relay 首批迁移混合。旧 Electron/Python 官方远控继续留作尚未迁移消费者的行为对照；新 Tauri 命令不能通过启动 `local-service-host`、命名管道、Unix socket 或回退 Python 来填补缺口。

本切片部分接续[整体 Rust + Tauri 迁移提案](2026-12-16-rust-tauri-gateway.md)，沿用[官方远控实验](../../implemented/feature/2026-11-04-zcode-official-remote-experiment.md)的 SID/MID、fresh ticket、owner epoch、KICKED 终结和未知写入不重放边界，以及[ZCode 连接选择与 API 配置](../../implemented/feature/2026-11-04-zcode-connection-choice-and-api.md)的显式选择与登录/连接分离。它不撤销[三端本机 RPC 决定](../../implemented/architecture/2026-11-04-official-local-rpc-platforms.md)对当前旧 Electron/Python consumer 的约束；仅说明未来 Tauri consumer 不得复用该旧 IPC，直到 Rust 功能对等和退役验收完成。桌面进程不运行 Gateway 的边界见[当前 Tauri 命令宿主决定](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)。

链接解析、受信 local MID 读取和安全保存已分别按[链接解析](../../implemented/feature/2026-12-21-rust-tauri-zcode-link-validation.md)、[本机 MID 读取](../../implemented/feature/2026-12-21-rust-tauri-zcode-local-mid-reader.md)与[链接持久化](../../implemented/feature/2026-12-21-rust-tauri-zcode-link-persistence.md)落地。Windows DPAPI 登录文件、脱敏状态与 Rust secret handoff 见[登录文件存储](../../implemented/architecture/2026-12-22-rust-storage-windows-zcode-login-file.md)；用户可见登录入口及 flow/file 门禁见[隔离 Tauri 登录窗](../../implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)。该登录入口捕获官网 localStorage session，不实现外部 OAuth authorization-code exchange，也未通过真实账号验收。

Rust `bridge-zcode` 现有[纯状态 Relay owner 代次防护](../../implemented/architecture/2026-12-22-rust-zcode-relay-owner-guard.md)，并新增[官方 HTTP、Relay 配对、bootstrap、Channel 编码、ACK frame 与 Agent V4 owner gate 基础](../../implemented/architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)。Windows Tauri 将这组基础接入到一个[显式 fail-closed 管理动作](../../implemented/architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)：本机-only preflight 不申请 ticket；connect 只读已保存 DPAPI 登录，并仅在显式调用时取得 fresh ticket，再完成 Relay pairing、bootstrap、Agent V4 owner bind 后持有进程内连接。客户端不能提交连接参数，返回的 Relay owner 标识会被脱敏，断开不重连或重放。原版 ZCode 客户端面板通过[隔离登录窗](../../implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)完成登录。面板只浏览本次连接的工作区。跨工作区选择、真实官方账号及跨平台验收仍待完成。

项目目录和聊天页沿用 bootstrap 确认的本机工作区。每次连接生成独立的公开代次，首读和续页都验代次及当前项目归属，续页还核对上次签发的会话、行边界、revision 和 log epoch。历史 RPC 固定 `residency=resident-only`，缺少驻留进程时结束读取。沿用原版客户端管理面板的状态刷新和折叠行，显式展开才读消息，刷新或断开后丢弃旧结果。 空闲与业务读取共享[持续配对检查](../../implemented/architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)。原版面板只按匹配代次清除已断开的连接。

## Alternatives considered

- **继续只在旧 Electron/Python 路径维护** — 可继续使用已经实证的 Relay 与安全存储实现，但会让 Tauri 缺失官方远控且保留 Python 退役阻塞，因此只允许作为迁移期间的行为基线。
- **让 Tauri 通过旧 Python holder 或 Node helper 代理** — 可缩短首个可见功能的开发时间，但仍依赖 Python/Electron、重新引入 Bridge 管理 IPC，并让退出生命周期和凭据 owner 跨进程，因此拒绝。
- **把官方协议塞进通用 Codex provider 或复用 ZCode private-pipe** — 可复用客户端 UI 或传输工具，但会混淆不同身份、Relay owner 和本机进程所有权；官方 Relay 必须保持独立 provider crate。

## Acceptance criteria

- Rust URL parser 与现有 `parseLink` 行为兼容并拒绝未知/重复查询键、userinfo、fragment、错误 origin/path、空白或超界 SID/MID；Tauri 校验必须再绑定真实本机 MID。
- 登录与凭据使用隔离、明确用户触发及系统安全存储；测试覆盖过期授权、账号/provider 不符、旧密文拒绝/迁移、晚到回执和并发配置变化，所有秘密都不进入 renderer 或日志。
- Relay 合成协议测试覆盖 exact SID/MID、唯一目标、fresh ticket、握手/请求 ID、KICKED、超时清理、断线代次失效与工作区 owner 校验；真实官方登录必须另外记录，不以合成测试替代。
- 只读 workspace/session/history 响应绑定已核验 Relay owner；不支持写动作明确拒绝，断线未知操作不重放。
- Tauri allowlist 和 Rust 边界检查证明新路径不调用 `desktop.py`、Electron、Bridge 管理 IPC、本机 listener 或旧 Python fallback；旧 Electron consumer 只在迁移期保留。
- Windows x64、macOS 双架构、Linux 桌面与 Linux CLI 分别构建和原生验收后，才移除旧 ZCode Electron/Python consumer 与相应打包依赖。

## Risks

官方服务和 Relay 可能与固定开源 ZCode 源码不同；实现必须以实际响应验证，不因版本名假定兼容。KICKED 可能代表同设备终端被替换，禁止后台自动抢占。macOS、Windows 与 Linux 的安全存储及登录浏览器回调不同，某平台尚未通过真实登录时该平台能力必须保持不可用而非退回 Python。用户数据与旧凭据迁移必须隔离新旧 writer，未知身份或文件变化时保持原资料不变。
