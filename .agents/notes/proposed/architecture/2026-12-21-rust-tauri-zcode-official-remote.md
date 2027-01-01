# Agent Note: Rust/Tauri ZCode 官方远控迁移

Status: proposed

## Problem

Windows、Mac 与 Linux 桌面已有官方链接、隔离登录窗、显式连接和只读会话面板。[Rust 运行链切换](../../implemented/process/2026-12-30-rust-runtime-cutover.md)移除旧本机 RPC 入口后，官方服务互通、凭据和完整平台验收仍待完成。

## Proposal

新增独立 `bridge-zcode` Rust crate，保存官方远控的链接类型、Relay protocol、连接 owner 与只读 workspace/session/history 适配；`bridge-desktop` 通过本进程内 typed API 使用它，不调用 Electron、Python、旧 Gateway 或 Bridge 管理 IPC。Tauri 命令只暴露精确 allowlist 的配置、显式登录/连接/断开和只读查询。任何创建、发送、审批、停止或未覆盖操作都明确失败关闭；断线、owner 更改和未知写入结果不得自动重放。

远控链接只接受 `https://zcode.z.ai/remote/v4`，只允许 `sid`、`mid`、`name`、`app_version` 且每个键最多一次；存储和回包中的凭据与链接分离。每次显式连接必须向官方服务取得新 terminal ticket，核验当前账号中唯一匹配的 SID/MID 和在线状态，再验证 Relay 的 SID、terminal owner、request ID、bootstrap、workspace-bridge 身份及 Agent V4 handshake。Relay epoch、设备 MID 与连接代次共同界定读取 owner；未核验或改变的身份不提升为可读会话。

官方登录由用户显式启动。Windows、Mac 和 Linux 桌面在独立的 WebView 读取官网版本 1 的 `oauth:browser_session` 并复核设备、链接和存储身份。JWT 只由受限登录窗口提交给 Rust。Windows 使用当前用户 DPAPI，Mac 使用[私有资料容器](../../implemented/architecture/2026-12-29-rust-macos-zcode-profile-vault.md)，Linux 用[系统密钥环](../../implemented/architecture/2026-12-31-linux-zcode-secret-service.md)保存随机密钥。CLI 网关没有这条桌面命令。原 App 和旧 Bridge 的凭据不自动导入。

Tauri 只读查询已核验 owner 的工作区、会话与历史。本机 ZCode private-pipe 属于另一条 provider 路径。正式命令走 Rust 进程内接口，禁止借旧网关、`local-service-host` 或本机管理套接字代行操作。

本切片部分接续[整体 Rust + Tauri 迁移提案](2026-12-16-rust-tauri-gateway.md)，沿用[官方远控实验](../../implemented/feature/2026-11-04-zcode-official-remote-experiment.md)的 SID/MID、fresh ticket、owner epoch、KICKED 终结和未知写入不重放边界，以及[ZCode 连接选择与 API 配置](../../implemented/feature/2026-11-04-zcode-connection-choice-and-api.md)的显式选择与登录/连接分离。[旧本机 RPC](../../implemented/architecture/2026-11-04-official-local-rpc-platforms.md)保留原有权限理由，当前 Tauri 使用 Rust 命令。桌面进程不运行 Gateway 的边界见[当前 Tauri 命令宿主决定](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)。

链接解析、受信 local MID 读取和安全保存已分别按[链接解析](../../implemented/feature/2026-12-21-rust-tauri-zcode-link-validation.md)、[本机 MID 读取](../../implemented/feature/2026-12-21-rust-tauri-zcode-local-mid-reader.md)与[链接持久化](../../implemented/feature/2026-12-21-rust-tauri-zcode-link-persistence.md)落地。Windows DPAPI 登录文件、脱敏状态与 Rust secret handoff 见[登录文件存储](../../implemented/architecture/2026-12-22-rust-storage-windows-zcode-login-file.md)；用户可见登录入口及 flow/file 门禁见[隔离 Tauri 登录窗](../../implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)。该登录入口捕获官网 localStorage session，不实现外部 OAuth authorization-code exchange，也未通过真实账号验收。

Rust `bridge-zcode` 现有[纯状态 Relay owner 代次防护](../../implemented/architecture/2026-12-22-rust-zcode-relay-owner-guard.md)，并新增[官方 HTTP、Relay 配对、bootstrap、Channel 编码、ACK frame 与 Agent V4 owner gate 基础](../../implemented/architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)。Windows、Mac 与 Linux Tauri 将这组基础接入到一个[显式 fail-closed 管理动作](../../implemented/architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)：本机-only preflight 不申请 ticket；connect 只读平台安全存储中的当前登录，并仅在显式调用时取得 fresh ticket，再完成 Relay pairing、bootstrap、Agent V4 owner bind 后持有进程内连接。客户端不能提交连接参数，返回的 Relay owner 标识会被脱敏，断开不重连或重放。原版 ZCode 客户端面板通过[隔离登录窗](../../implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)完成登录。面板只浏览本次连接的工作区。跨工作区选择、真实官方账号及跨平台验收仍待完成。

项目目录和聊天页沿用 bootstrap 确认的本机工作区。每次连接生成独立的公开代次，首读和续页都验代次及当前项目归属，续页还核对上次签发的会话、行边界、revision 和 log epoch。只有[当前握手](../../implemented/simplification/2026-12-28-current-ai-protocols.md)明确声明 `residentRowsRange` 后才绑定连接。历史 RPC 固定 `residency=resident-only`，缺少驻留进程时结束读取。沿用原版客户端管理面板的状态刷新和折叠行，显式展开才读消息，刷新或断开后丢弃旧结果。空闲与业务读取共享[持续配对检查](../../implemented/architecture/2026-12-22-rust-zcode-official-http-relay-codec.md)。原版面板只按匹配代次清除已断开的连接。

## Alternatives considered

- **继续只在旧 Electron/Python 路径维护** — 可继续使用已经实证的 Relay 与安全存储实现，但会让 Tauri 缺失官方远控且保留 Python 退役阻塞，因此只允许作为迁移期间的行为基线。
- **让 Tauri 通过旧 Python holder 或 Node helper 代理** — 可缩短首个可见功能的开发时间，但仍依赖 Python/Electron、重新引入 Bridge 管理 IPC，并让退出生命周期和凭据 owner 跨进程，因此拒绝。
- **把官方协议塞进通用 Codex provider 或复用 ZCode private-pipe** — 可复用客户端 UI 或传输工具，但会混淆不同身份、Relay owner 和本机进程所有权；官方 Relay 必须保持独立 provider crate。

## Acceptance criteria

- Rust URL parser 与现有 `parseLink` 行为兼容并拒绝未知/重复查询键、userinfo、fragment、错误 origin/path、空白或超界 SID/MID；Tauri 校验必须再绑定真实本机 MID。
- 登录与凭据使用隔离、明确用户触发及系统安全存储；测试覆盖过期授权、账号/provider 不符、旧密文拒绝/迁移、晚到回执和并发配置变化，所有秘密都不进入 renderer 或日志。
- Relay 合成协议测试覆盖 exact SID/MID、唯一目标、fresh ticket、握手/请求 ID、KICKED、超时清理、断线代次失效与工作区 owner 校验；真实官方登录必须另外记录，不以合成测试替代。
- 只读 workspace/session/history 响应绑定已核验 Relay owner；不支持写动作明确拒绝，断线未知操作不重放。
- [发行运行链切换](../../implemented/process/2026-12-30-rust-runtime-cutover.md)已经移除旧入口。Tauri 命令白名单和 Rust 边界检查须证明远控独立于 Bridge 管理 IPC 和本机监听。
- Windows x64、macOS 双架构、Linux 桌面与 Linux CLI 按各自的能力和权限范围独立构建与验收。Linux Secret Service、Windows DPAPI 和 Mac 资料容器的隔离测试已分别留证，真实账号、签名、公证和 ARM64 Linux 仍需另验。

## Risks

官方服务和 Relay 可能与固定开源 ZCode 源码不同；实现必须以实际响应验证，不因版本名假定兼容。KICKED 可能代表同设备终端被替换，禁止后台自动抢占。macOS、Windows 与 Linux 的安全存储及登录浏览器回调不同，某平台尚未通过真实登录时该平台能力必须保持不可用而非退回 Python。用户数据与旧凭据迁移必须隔离新旧 writer，未知身份或文件变化时保持原资料不变。
