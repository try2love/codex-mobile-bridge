# Agent Note: Rust ZCode 官方 HTTP、Relay 与 Channel 编码边界

Status: implemented

## Problem

Rust `bridge-zcode` 原先只有官方远控链接解析、本机 MID 绑定和本地 owner 状态机，尚无安全的设备/ticket 请求、官方 Relay 终端认证或 ZCode ChannelClient 二进制协议实现。直接把旧 Electron/Python consumer 当作 Rust transport 会保留桌面旧运行链；只做 JSON RPC 又不能保留上游 binary/undefined 语义。

## Decision

`bridge-zcode` 独立实现三段可组合协议基础：

- `OfficialJwt` 持有零化内存 secret；`OfficialHttp::new` 固定访问 `https://zcode.z.ai`，禁用跳转并为完整准备操作施加超时。`prepare(jwt, link, local_mid)` 先在任何网络前核对精确本机 MID，再通过固定 `/api/v1/remote/device` GET 验证账号里 SID/MID 唯一匹配且在线，随后用固定 `{"role":"terminal"}` 向 `/api/v1/remote/token` POST 申请新的 terminal ticket。响应有界至 1 MiB；JWT、ticket 与上游正文不进入 `Debug`、错误或日志。Ticket 保留匹配的 SID/MID 与单调时钟 expiry，secret 在对象释放时清零。
- `RelayConnector` 固定使用 `wss://zcode.z.ai/api/v1/remote/ws2`。每次明确连接只使用刚取得的 ticket，在内存构造携带 token/MID 的协议 URL，发送 `auth_init` 后精确核对 auth SID、terminal SID 与 `matched` 配对；KICKED、协议异常、超时和断线都终结当前尝试，不自动重连或重新申请 ticket。Relay 成功配对只返回 pending `RelayAttempt`，调用方还必须在握手和工作区 owner 证据取得后调用既有 `RelayOwnerGuard::bind`；配对成功本身不等于 session owner 已验证。
- `rpc_codec` 提供 tag `0..6` 的值编解码、LE base128 varuint、ChannelClient `[100, id, channel, method] + args` 请求及 `[201, id] + value` 响应。JSON object 按 JavaScript 属性顺序编码，object 的 `undefined` 属性省略；JSON array 中 undefined 使用 `null`。非 JSON array 使用有标签编码。帧和值最多 16 MiB、嵌套深度 64、集合条目 65,536；截断、未知标签、非 canonical varuint、超限和无效 JSON 失败关闭。
- `AckFrameAssembler` 与 `RelayFrameEncoder` 分别重组入站消息与生成出站分片，精确绑定 bridge session/generation/recovery identity、物理和逻辑序号、fragment 顺序、canonical Base64、1 MiB physical envelope、16 MiB logical message、64 fragments 与 30 秒 assembly deadline。encoder 对序列化后的 envelope 做有界二分求片长，先完成所有 frame 验证才提交序号；assembler 使用 CRC32/IEEE 校验完整消息，只有长度和 checksum 都匹配才返回 `rpc-frame-ack`。每个序号/身份/帧错误会终结 assembler，迟到的重复帧仅在内容与已记录帧逐字段相同的情况下幂等处理。
- `RelayConnection::bootstrap` 先用独立 request ID 请求 bootstrap 与工作区列表，再仅从服务端返回项选择不带 remote/workspace identity 的 local workspace，显式打开该 workspace bridge，并精确核对 window-control session、bridge session 和路径回显。乱序/迟到回执不会匹配当前请求；bridge-ready 前到达的 frame 仅按大小上限缓冲。bootstrap 成功不 bind owner，失败会按当前 attempt 代次终止。
- `RelayRpcSession` 复用分片、ACK 和值编解码。只有确认 Channel Initialize `[200] + Undefined` 才允许请求 ID `0`。命令限定为 `helloConversationV4`、`initializeConversationV4`、`project/readTree` 和固定 `resident-only` 的 `conversationRowsRangeV4`。原生进程未驻留时只结束本次历史读取。请求 ID、终端、配对或 ACK 身份错误，收到 KICKED、超时或断线时终止连接。
- `VerifiedAgentRelay::connect` 在 bootstrap 后按[当前协议](../simplification/2026-12-28-current-ai-protocols.md)验证 V4 hello。除版本 3、连接 ID、`web-remote-replayable` 和 `replayable` 外，还检查消息类型、服务端时间、认证结构、原生对话框、终端、二进制帧及压缩能力。服务端必须明确声明 `residentRowsRange=true`。只在请求里附加 `resident-only` 无法证明对方会遵守，预读可能唤醒冷会话。
- 握手通过后才发送固定 `clientHello`，使用调用方提供的稳定客户端 ID、`clientKind=web`、`appVersion=unknown`、`workspaceHookReviewUi=true`。收到 `{ok:true}` 初始化回执并核实工作区与窗口身份后才绑定本次 `RelayOwnerGuard`。错误或代次变化终止尝试。服务端返回的历史序号、修订与行号必须在可精确表示的整数范围内。协议层不保存凭据，JWT 不进入页面。

显式连接后，`VerifiedAgentRelay::monitor` 独占 socket、分片序列和历史游标。空闲和读请求都沿用上次匹配终端的配对确认，每 5 秒查询一次，15 秒未收到有效确认即断开。收到命令可取消等待，但须先完成已接收帧的校验和 ACK。连接结束或桌面退出后丢弃所有未决读取。终端凭据、面板和历史授权见[显式 Tauri 连接](2026-12-22-rust-tauri-zcode-explicit-connect.md)、[登录文件](2026-12-22-rust-storage-windows-zcode-login-file.md)和[连接代次](2026-12-22-rust-zcode-relay-owner-guard.md)。跨平台验收由[远控提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)跟踪。

## Alternatives considered

只在业务 RPC 等待期间处理心跳能省掉后台任务，空闲期间却无法处理终端替换。每次请求重新计时还会让持续短请求掩盖失联。单个读取任务把配对期限与业务超时分开，后台只收发协议控制帧。

- **继续只在 Electron/Python 运行官方 consumer** — 能继续复用已有工作区和登录流程，但会延续旧桌面运行链，不能让新 Rust 入口承担 ZCode 协议，因此仅作为迁移期行为基准。
- **在 Tauri command 里直接实现 URL、HTTP、WebSocket 和二进制编码** — 可缩短本地调用路径，但会让 desktop UI host 直接拥有 provider 协议细节，并难以独立做 synthetic protocol tests；这些职责留在 `bridge-zcode`。
- **把 ChannelClient 数据统一转为 JSON** — 更容易用 Serde，但丢失 undefined、Buffer/VSBuffer、整数及稳定 JS object 序列化语义，不能作为现有 ACK Relay 的线上替代，所以保留显式 tag codec。
- **收到 `auth_ack` 后立刻标记会话 owner** — 可少等 bootstrap，但 Relay terminal pairing 不证明 window-control session、bridge connection 或工作区身份，故 owner 要到后续证据全部核验后再 bind。

## Consequences

配对检测覆盖后台停留和连续请求，代价是当前连接持续使用一个异步任务及心跳流量。失效后需要用户重新连接。真实官方服务兼容性仍需独立验收。

## Verification

- Windows x64 和 WSL Debian x64 的 `cargo test --locked -p bridge-zcode` 分别通过 97 和 96 项。回环 Relay 等待两次空闲查询，先确认再返回 KICKED。终止前只观察到两次握手 RPC。另一用例将配对确认时间设为过期，验证下一次业务读取在写入前失败。

- `cargo test --locked --offline -p bridge-zcode`：59 项通过；覆盖链接、owner、HTTP、Relay pairing、bootstrap、Agent V4 hello/initialize parser、RPC driver、RPC value codec 与双向 frame codec。包括 upstream hello request/response vectors、Channel Initialize ACK、1.4 MiB reply reassembly、early frame buffer、exact bridge owner echo、bad request/RPC IDs、write deny、KICKED、timeout、>1 MiB frame roundtrip、physical cap、超 64 片拒绝与不消耗序号、CRC/replay/identity/order/expiry refusal。
- `cargo test --locked --offline --workspace`：582 项通过、3 项忽略；workspace strict Clippy、格式检查、Rust boundary checker 及 Notes 校验均通过。Windows `bridge-desktop` target check 与 storage Windows test target check 继续通过。
- `cargo clippy --locked --offline -p bridge-zcode --all-targets -- -D warnings`、`cargo fmt --all -- --check` 通过。
- `cargo test --locked --offline --workspace`：553 项通过、3 项忽略；`cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、格式检查通过。`cargo check --locked --offline -p bridge-desktop --target x86_64-pc-windows-msvc` 通过 189 个 crate 编译。
- Windows `cargo check --locked --offline --tests -p bridge-storage --target x86_64-pc-windows-msvc` 通过；`cargo test --locked --offline -p bridge-storage` 69 项通过，storage strict Clippy 通过。Windows DPAPI tests 是合成当前用户 round-trip / wrong-purpose entropy 编译与逻辑测试，不读取真实登录。
- `node scripts/check-rust-boundaries.cjs` 通过 13 crate；`npm run verify-notes` 与 `git diff --check` 通过。
- 全部 provider、Relay 与 credential 测试均为 fake HTTP/WS 或内存 synthetic vector；没有连接官方服务、真实 ZCode 账号/设备或用户会话。
- 2026-12-22 Linux ext4 复验：`cargo test --locked --offline -p bridge-zcode` 76 项通过。Relay terminal-error 合成测试只对 `Silent` 分支使用 50ms 超时；KICKED、InvalidAck 与 Close 分支使用 1s，避免把本机调度延迟误判为协议超时；HTTP invalid-ticket 用例定向重跑通过。仍未访问真实服务或用户数据。
- 回环 HTTP 夹具使用独立的直连客户端，等待连接限时五秒。系统代理会在设备请求或票据请求到达夹具前返回传输错误，掩盖预期的 401 和非法票据。单独在运行脚本里清理代理会遗漏直接运行的测试。Debian 在回环代理不可达、绕过列表为空的进程环境下连续 24 轮通过全部 10 项 HTTP 测试。正式官方请求沿用原客户端代理策略。
