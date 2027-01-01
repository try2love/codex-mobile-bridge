# Agent Note: 自建共享中继迁移为独立无 GUI Rust 服务

Status: implemented

## Problem

自建共享中继服务器（`relay/`）仍以 Python 与 `aiohttp` 运行，负责邀请码发放、设备注册、手机配对、`/d/<device>/` 多电脑作用域隔离、WebSocket 请求转发、8 窗口二进制下载流控、Web 管理后台以及云 HTTP 帧校验（`relay/http_framing.py`）。在分支推进全量移除 Python 时，共享中继必须拥有协议、SQLite 表结构、CLI 参数及安全边界完全等价的独立 Rust 服务与测试，同时不能违反桌面 Tauri 不承载网络监听器、Linux `bridge-cli` 为唯一本机 Gateway 入口的宿主边界；且在旧 Python Gateway 消费者（`bridge/features/network/{shared_relay,cloud_connector,cloud_web}.py`、`bridge/api/updates.py` 等）尚未全部断开前，不能提前删除 Python `relay/` 包破坏双向消费。

## Decision

新增独立无 GUI 的 Rust 服务包 `rust/relay`（crate 与二进制名均为 `bridge-relay`），以 Axum + Tokio + Rusqlite 实现与 Python `relay/` 完全兼容的共享中继服务、CLI 管理入口和协议校验库，不依赖 `bridge-desktop`、`bridge-gateway` 或任何 Tauri/桌面运行时：

1. **包拓扑与宿主隔离**：`bridge-relay` 是平级独立服务器包，不链接本机会话、模型目录或桌面控制模块；Tauri 桌面继续只运行本机命令（见[桌面命令宿主决定](2026-12-20-rust-desktop-command-host.md)），不内嵌也不自动拉起 `bridge-relay`。`rust/relay` 已并入根 `Cargo.toml` 的 `workspace.members`，并在 `scripts/check-rust-boundaries.cjs` 登记为无内部依赖的独立服务端叶包（仅允许 `bridge-gateway` 与 `bridge-relay` 两个无桌面服务端包链接 `axum`，并显式校验 `bridge-desktop` 绝不依赖 `bridge-relay`）。
2. **SQLite 元数据与凭据隔离（`rust/relay/src/registry.rs`）**：保持 `relay.sqlite3`（WAL、`busy_timeout=10s`、Unix 目录 `0700` / 文件 `0600`）原六张表（`invitations`、`devices`、`pairs`、`phones`、`admin_credentials`、`admin_sessions`），所有邀请码、设备令牌、配对 claim、手机会话令牌、管理密钥与管理会话令牌均以 32 字节无填充 URL-safe Base64 生成，数据库只存 SHA-256 小写十六进制摘要。跨连接邀请注册、配对申领与一次性消费均使用 `BEGIN IMMEDIATE` 原子事务；每设备最多 16 部有效手机、180 天滚动续期（剩余不足 179 天时每日最多写库一次）；撤销或过期凭据永不因续期复活。管理员 Cookie `codex_relay_admin`（`Path=/relay/admin/`，8 小时有效）与设备 Bearer 令牌、手机 `codex_mobile_session` 严格不可互换，`admin-token` 轮换立即清空全部 `admin_sessions`。
3. **两套校验职责继续分离（`protocol.rs` vs `http_framing.rs`）**：严格保留[上游共享中继与云 HTTP 转发分别校验](2026-11-14-shared-relay-cloud-framing.md)的契约。`bridge_relay::protocol::validate` 只允许共享中继白名单内的 `GET`/`POST` 操作，并将未开放的管理/本地操作映射为 HTTP `403`（不使手机登录失效）；`bridge_relay::http_framing::{validate_http_request, request_headers}` 保持云链路通用的源相对路径、HTTP method token、20 MiB 长度上限、读请求禁带正文及强 ETag 单段有界 `Range` 校验。
4. **网络边界、流控与未知写入不重放（`server.rs`、`stream.rs`、`assets.rs`）**：
   - 中间件强制核对精确 `Host`、同源 `Origin`、跨站 `Sec-Fetch-Site`（仅豁免固定无状态的 Mermaid 渲染脚本 `GET`），并在解析前拒绝任何非 `identity` 的 `Content-Encoding`（返回 `415`，防止压缩绕过 4 KiB 控制报文上限或共享 128 MiB 缓冲预算）。
   - 多电脑同浏览器 Cookie 并存时逐一核验同名 `codex_mobile_session`，绝不让根路径旧 Cookie 选中错误设备；所有非 `GET` 请求强制校验同源 `Origin` 与常量时间 `X-CSRF-Token`。
   - 设备 WebSocket（`/relay/device/ws`）拒绝携带 `Origin` 的浏览器连接，保持 200 台在线设备上限、25 秒心跳、最多 64 路总并发 / 单机 12 路并发、事件流 24 路总并发 / 单机 6 路并发。同设备重连立即清理旧 `discovery`/`sessionSync` 并失败旧连接在途请求。
   - 支持 `?protocol=2` 与 `X-Bridge-Session-Sync` 协商，转发 `64 KiB` 块、`WINDOW=8` 信用确认（`ack`/`cancel`）二进制下载流与 `text/event-stream` 无固定长度订阅流；在途撤销或断流直接中止底层响应流，绝不向已部分发送的文件尾部拼接 JSON 错误。
   - 非事件类 `POST` 在设备断线或超时时一律返回 `504` 与 `code: "outcome_unknown"`，绝不在重连后自动重放；其余读取或事件流断线返回 `503` 与 `code: "device_offline"`。
   - 静态工作台注入 `/relay/mode.js`，保留 ETag `304` 协商、大于 1 KiB 文本资源按需 `gzip` 压缩，以及 `/html-preview-shell`、`/visualize-shell`、`/mermaid-render-shell` 的手机登录校验、禁查询串和独立沙箱 CSP。
5. **独立部署**。Linux 安装包只含服务程序、systemd 模板、说明和许可。管理后台与配对页按固定文件嵌入，工作台及预览资源由中继与 Gateway 共用的 `rust/web-assets/build.rs` 根据公开 URL、资源清单和脚本顺序生成。页面入口与预览壳先做设备登录检查，独立静态分发器只接受公开资源。两者共享构建规则，各自执行请求鉴权。服务在 SIGINT 时关闭设备连接并等待请求结束。
6. **管理命令**。`bridge-relay --data-dir <dir> {invite,devices,admin-token,revoke,serve}` 接替 Python 命令入口，保留 JSON 和 SQLite 契约。默认要求 HTTPS origin，回环测试显式使用 `--test-http`。旧连接器、云 HTTP 转发与集成夹具仍导入 Python 协议和服务模块，按消费者逐一退役。

## 记录归属

检索活跃 `proposed`、`implemented`、`rejected` 中的 `relay`、`shared-relay`、`relay.protocol` 与 `relay.http_framing`：

- [上游共享中继与云 HTTP 转发分别校验](2026-11-14-shared-relay-cloud-framing.md)：部分重叠。共享中继操作表与云通用 HTTP 帧校验分离的决定继续成立，本篇将其完整迁移至 `rust/relay/src/{protocol,http_framing}.rs` 并双向互链。
- [桌面命令宿主决定](2026-12-20-rust-desktop-command-host.md)与[桌面控制台、网关与远端助手迁移到 Rust](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：部分重叠。桌面不链接 HTTP 服务、Linux CLI 独占本机 Gateway 的约束不变；`bridge-relay` 作为独立远端无头中继服务包存在。
- [VNT 统一云传输](2026-12-02-vnt-cloud-transport.md)与[ZCode 官方 HTTP 中继编解码](2026-12-22-rust-zcode-official-http-relay-codec.md)：无关。两者分别管账号云传输与 ZCode 官方客户端出站协议，不替代自建邀请码共享中继。

未发现被完全吸收或过时的活跃提案，不归档或否决既有笔记。

## Alternatives considered

- **运行时加载源码目录**便于直接修改页面，但部署到另一台机器会丢失编译机路径。随包另复制完整目录还要维护第二套资源白名单。编译时嵌入使页面和服务一起校验、一起更新，代价是修改页面后需要重建二进制。

- **直接复用 `rust/zcode` 的中继客户端或 `mobile/shared/cloud` 代替 `relay/`**：可少建一个服务端包，因为它们已包含 WebSocket/帧处理逻辑；但 `bridge-zcode` 是面向官方 ZCode 服务的客户端连接器，不含多租户邀请注册表、手机配对状态机、`/d/<device>/` 浏览器作用域隔离或 Web 管理后台，强行混用会破坏两套授权模型。
- **把共享中继路由并入 `bridge-gateway`**：可共享 Axum 依赖和静态资源打包脚本；但 `bridge-gateway` 链接了本机 Codex/Claude 会话和本机存储，违反自建中继“无本机模型凭据、无会话执行器、仅做无头路由”的最小信任边界，也会污染 Linux `bridge-cli` 的包体积与职责。
- **在本批次直接删除 Python `relay/` 与 `tests/test_relay_admin.py`**：能立即减少 Python 文件数；但核查发现 `bridge/features/network/{shared_relay,cloud_connector,cloud_web}.py`、`bridge/api/updates.py` 和 `tests/test_shared_relay.py` 等仍在直接导入 `relay.protocol`、`relay.http_framing`、`relay.stream` 和 `relay.server`，在那些消费者完成 Rust 切换前删除会立即破坏现有测试与消费者。

## Testing

在工作树 `refactor/rust-tauri` 分支离线编译并实测验证：

- `cargo test --locked --offline -p bridge-relay`：14 项集成与协议测试全部通过（`tests/relay_admin.rs` 6 项完整覆盖默认禁用、CLI 与 Web 邀请发放、设备在线与撤销断连、三类凭据不可互换、Origin/CSRF/Host/跨站拒绝、CLI 轮换密钥使会话立即失效与 SQLite 无明文密钥、30 次/分钟登录限流及邀请时长校验；`tests/relay_service.rs` 8 项覆盖跨连接原子消费邀请码、配对所有权与防重放、共享中继白名单与云 HTTP 帧分离、错机响应隔离、断线 `POST` 返回 `504 outcome_unknown` 且重连不重放、非 `identity` 压缩请求 `415` 拦截、同浏览器双机 Cookie 作用域隔离、8 窗口 `64 KiB` 二进制流下载与 `ack`、SSE `/api/updates` 订阅及退出撤销断流、地址发现密钥与预览沙箱 CSP）。
- 跨运行时真互通实测：启动编译后的 `bridge-relay.exe serve --test-http` 独立进程，由现有未改动的 Python `bridge.features.network.shared_relay.{Controller, Connector}` 真实走 HTTP/WebSocket 注册、上线、配对、批准，并通过手机 Cookie/CSRF 完成 `/api/sessions` 查询、`768 KiB`（12 个 `64 KiB` 块，跨 `WINDOW=8` 信用窗口）二进制流完整下载、`Range: bytes=10-109` 分段 `206` 下载及设备撤销（输出 `CROSS_RUNTIME_E2E_OK bytes= 768000`）。
- 既有 Python 消费者回归：`$env:PYTHONPATH='tests'; python -B -m unittest tests.test_relay_admin tests.test_shared_relay tests.test_http_forwarding` 共 46 项全部通过；`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 通过。
- Windows Rust 命令与打开同一临时数据库的旧版 Registry 完成邀请注册、设备列表、管理密钥轮换、旧登录失效及撤销。命令子进程回归由 Rust 测试负责，旧版 Python 测试覆盖独立数据库连接和旧 HTTP 消费者。
- `bash scripts/cargo-linux.sh package-linux relay` 生成 Linux x64 包并校验摘要。WSL Debian 的隔离文件系统只映射解包目录、动态库、测试脚本与 Node。运行 `scripts/smoke-rust-relay.cjs` 验证管理页、CLI 和 Web 邀请、设备注册、同源和 CSRF、手机批准、未授权重定向、工作台、三种预览、撤销、私有文件权限及 SIGINT 零码退出。ARM64 有打包夹具覆盖，实际执行、公网 TLS/WSS、systemd 常驻与 200 台设备压测待验收。

## Consequences

共享中继服务端、管理 CLI、协议白名单与云 HTTP 帧校验均具备经过实测的纯 Rust 实现，且与现有 Python 连接器在线路协议与 SQLite 文件格式上双向兼容。

部署模板与管理文档使用独立 Rust 包。过渡期仍需维护 Python 消费者的导入契约，终端服务升级和客户端出站连接器接入分别验收。
