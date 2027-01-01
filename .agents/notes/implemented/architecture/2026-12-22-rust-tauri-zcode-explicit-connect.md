# Agent Note: Tauri ZCode 显式连接动作

Status: implemented

## Problem

协议层、Windows DPAPI 登录文件和脱敏状态读取已经存在，但桌面控制台没有一个只由 Rust 持有秘密、明确触发且生命周期受控的 ZCode 连接入口。若让 renderer 取得 JWT 或自行拼 Relay 请求，会重新引入跨层凭据泄露和自动重连风险。

## Decision

Windows、Mac 与 Linux 桌面提供 `zcodeOfficialConnect` 与 `zcodeOfficialDisconnect`，两个动作只接受 `null` 参数并持有 Console write gate。Connect 从 Rust 私有资料目录读取对应平台安全存储中的已保存登录，使用受限 `with_zcode_login` 闭包在调用栈内构造 `OfficialJwt`；随后重新读取受信 local MID 和已保存官方链接，按 `OfficialHttp::prepare` 取得 fresh terminal ticket，建立 `RelayConnector`，完成 bootstrap/workspace identity echo 与 Agent V4 hello/initialize owner gate。成功结果只返回 `ready`、SID/MID、已核验 owner 和 `readOnly:true`；terminal SID、window-control session ID 与 connection ID 固定为 `[redacted]`，绝不返回 JWT、ticket token 或原始 RPC。

`zcodeOfficialPrepare` 只验证本机保存链接、本机 MID 与平台登录状态，返回 `ticketRequested:false`、`networkContacted:false`，不调用官方 HTTP、不申请或缓存 terminal ticket。只有显式 Connect 会调用 `OfficialHttp::prepare` 并为该次连接取得一个 fresh ticket，避免独立预检消耗或遗失一次性票据。

Console 持有本次连接的 `MonitoredRelay` 和 `RelayOwnerGuard`，由[唯一的读取任务](2026-12-22-rust-zcode-official-http-relay-codec.md)接收空闲心跳与终止帧；同一 Console 的重复 connect 返回相同脱敏 owner，disconnect 丢弃 relay 并终止对应 owner epoch，不重连、不重放。Relay、bootstrap 与 Agent handshake 的协议错误均终结对应 epoch；桌面动作在 bootstrap 或 Agent handshake 错误返回前再做一次 epoch-scoped 终止，避免未来协议路径变化留下 pending owner。client ID 当前是每个桌面进程启动时生成并保存在 Console 内存，后续持久化 client ID 必须另立存储决定。Windows、Mac 与 Linux 桌面共用此 connect 入口，Linux CLI 不暴露桌面登录命令。登录窗口由[独立隔离 WebView 决定](2026-12-22-rust-tauri-zcode-incognito-login-window.md)处理，不属于 connect action。前端 adapter 分别映射管理和只读动作，不含 OAuth state/code/JWT 字段，也不在 event payload 中广播秘密。

连接成功后，`zcodeOfficialLoginStatus` 提供随机的 `relayGeneration`。`zcodeOfficialBrowse` 仅返回 bootstrap 工作区内主根唯一匹配的本机项目和所属会话。`zcodeOfficialHistory` 每次核对当前链接、owner、连接代次和项目归属，续页还匹配当前连接签发的 session、行边界、revision 与 log epoch。历史 RPC 固定 `residency=resident-only`，避免被动读取唤醒项目。只投影 `visibility=visible` 的 `userInput` 和 `assistantText` 文字。连接存续期间拒绝修改链接。跨平台验收与旧版消费者退役由[官方远控迁移提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)跟踪。

原版 ZCode 账户面板现通过 `desktopSessions` 兼容层调用这些无参 Rust actions；面板确认连接模式后，Tauri 直接连 Relay，不触发旧 Gateway client toggle。原版折叠行按需加载首屏和更早文字，刷新或断开时清除旧内容并丢弃迟到结果。显式 Save/Login/Connect/Disconnect/Forget 复用原版按钮；外部手动 receipt 与旧 Electron credential migration fail closed，Forget 只清除相符的 Rust 私有登录。Windows 按对象句柄清除；[Mac 资料容器](2026-12-29-rust-macos-zcode-profile-vault.md)与 [Linux 系统密钥环](2026-12-31-linux-zcode-secret-service.md)路径核验数据库、行代次和密钥后以事务清除。

Parse/Save/ReadLink 回包只描述与当前本机 MID 绑定的链接配置，不携带 Relay 在线状态或可用性判断。原版面板的连接状态只从 `zcodeOfficialLoginStatus` 投影，避免旧链接回包覆盖真实的 Rust Relay 状态。

登录资料文件从申请票据前开始绑定，连接完成、读取状态和历史请求前后复核文件、设备与 owner。失效时只向主窗发送 `bridge:events` 的 `zcodeDisconnected`，内容为公开连接代次。原版面板即使在后台也清除对应的会话、消息与游标。旧连接迟到的通知不会覆盖新连接，在途状态回包也无法复活已关闭的代次。退出时桌面命令生命周期取消读取任务。

## Alternatives considered

- **让 renderer 读取 JWT 并直接建立 WebSocket** — 可少写 Rust glue，但会把秘密和网络 owner 暴露给网页，违反桌面权限边界，因此拒绝。
- **在启动时自动连接并保存 token** — 可减少点击，但会争抢终端、触发远端会话状态变化，且不符合显式连接和未知结果不重放规则，因此连接只由明确 action 触发。
- **通过旧 Electron/Python holder 代理** — 可快速复用旧 Relay，但保留旧运行链和管理 IPC，违背 Rust 迁移目标，因此拒绝。

## Consequences

Windows、Mac 与 Linux 桌面可查看已驻留会话，离线工作区需要用户先在原应用打开。代次变化使旧游标失效，用户需要重新展开会话。外部 OAuth exchange、持久 client ID 和官方服务实测仍待完成。

## Verification

- `tests/client-connections-ui.test.cjs` 覆盖停用、重连、旧代次失效和刷新期间断开。Chromium 与 WebKit 在 1100×850、820×640 上运行打包用的原版资源及模拟 Tauri IPC，核对分页、旧事件隔离、断开清空、显式重连和无自动重试。

- 合成桌面测试验证本机-only prepare 返回无网络/无 ticket 摘要且不改变 relay/owner；无登录时 connect fail closed、不写登录文件、不保留 relay/owner；非空 connect/disconnect 参数会被拒绝，owner response 只暴露已核验 SID/MID 和固定 `[redacted]` 标识。Windows、Linux 和 Mac 原生登录夹具分别核对平台安全存储、当前 session、忘记登录和远端命令拒绝。该测试不建立真实官方连接。
- `cargo test --locked --offline -p bridge-desktop`：102 项通过；`cargo test --locked --offline -p bridge-storage`：82 项通过，含 guarded login deletion stale replacement tests；strict Clippy 和 `cargo fmt --all -- --check` 通过。
- `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs`：123 项通过，覆盖原 UI ZCode action compatibility、typed Rust mapping 和无视觉重做。
- 本切片未连接真实 ZCode 服务、未读取真实用户凭据、未执行真实 Relay 或聊天操作；合成通过不构成官方账号或 Windows 真实服务验收。
