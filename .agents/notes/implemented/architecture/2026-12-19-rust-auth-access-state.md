# Agent Note: Rust 网关认证状态与来源 IP 访问边界

Status: implemented

## Problem

Rust 网关此前把登录会话、配对 grant 和失败次数放在每个 `Auth` 实例的进程内内存中。多监听入口各自创建认证对象，网关重启会丢失会话，失败计数也不按来源 IP 隔离；设备管理页因此不能安全地基于这些状态继续迁移。旧 Python 实现还要求精确 IP 规则、自动封禁和跨进程持久化，不能用一个只返回空列表的 UI facade 代替。

## Decision

[Preview 4](../process/2026-12-28-upstream-preview4-rust-tauri.md) 起，回环入口保留本机 HTTP，私网地址使用每个 Rust 资料目录独立持有的根证书签发短期服务器证书。公开引导请求只返回证书和与入口、挑战绑定的证明。登录和兑换要求设备持有相应密钥，Cookie 带 `Secure`。HTTP 与 WebSocket 在入口验证精确方法、路径及查询、Origin、进程代次、时间窗和单次 nonce。每个登录只接受绑定密钥的证明。路由续绑再验证当前路由、CSRF、设备标识和目标声明。重启保留设备身份并更换签名代次。

旧 Rust 可信设备的确认申请只在本次进程内保存五分钟。持有旧 Cookie 的客户端先证明设备密钥，再由操作者在控制台选定登录并输入同一手机上的六位码。确认完成后只保留该公钥。已登录设备可沿用同一地址从 HTTP 到 HTTPS 的旧路由摘要。旧 Python 资料按[显式导入范围](../feature/2026-12-22-rust-cli-legacy-profile-import.md)处理。

原生直连使用实例专属的 `codex_mobile_session_<24 位小写十六进制>`，后缀取自当前 Rust 认证账本的持久随机值。旧 Rust 预览浏览器在同一资料目录内仍能提交原名称。仅当新名称缺席且旧令牌通过当前账本、有效期和 IP 检查时，`/api/auth` 才用相同令牌更新名称并清除旧名。新名存在时始终以新名为准。会话时长与可信设备标记由服务端账本决定，原生 User-Agent 只用于识别客户端。原生客户端按固定格式选择 Cookie，保留旧名前缀会使[移动订阅](2026-12-24-rust-mobile-events-runtime.md)在请求发出前失去登录身份。

Rust 网关现在为所有 HTTP 监听入口共享一个 `Auth` 服务，并在新的 Rust 资料目录中使用 `bridge_storage::AuthStateStore` 持久化认证状态。SQLite 只保存版本化的单行 blob，事务写入、WAL/FULL 同步、五秒 busy timeout、大小上限和私有文件权限由存储层强制；损坏、未知 schema、符号链接和超限状态失败关闭。Bearer token 只以 SHA-256 摘要作为会话键落盘，cookie 命名空间和会话在同一网关重启后保持，用户名、盐或密码哈希变化会撤销已有会话与配对 grant。

认证状态记录会话来源 IP、配对 grant、按 IP 的失败时间窗和自动封禁集合。连续五次密码失败会封禁该 IP 并撤销该 IP 的会话，封禁优先于白名单。配对单独记录每个来源五分钟内的八次失败，成功兑换同新登录一起提交，详见[控制台设备管理与手机配对](../feature/2026-12-25-rust-cli-device-access.md)。`bridge_domain::IpAccessPolicy` 只允许精确 IP，拒绝 CIDR、zone ID、重复和超过 256 项的列表，启用白名单时不得为空，并归一 IPv4-mapped IPv6。

HTTP 服务通过 Axum `ConnectInfo<SocketAddr>`取得真实 TCP peer；生产监听器使用 `into_make_service_with_connect_info`，缺失连接信息的仅限测试夹具才使用回环默认值。请求不会读取或信任 `X-Forwarded-For`、`CF-Connecting-IP` 等浏览器可伪造的头。登录、配对、认证状态和已建立会话的准入均按该来源 IP检查；可信代理链和 HTTPS 反向代理入口留待独立切片，在安全边界落地前不启用转发头。

Linux `bridge-cli` 是唯一服务入口。控制台通过 `AuthDevicesCommand` 管理列表、用量、规则、封禁、撤销和重命名。命令结果排除 CSRF、bearer token 和密码，设备 ID 供本机管理使用。Tauri 本机边界见[桌面命令宿主决定](2026-12-20-rust-desktop-command-host.md)。已登录用户自己的统计经受保护的 `GET /api/session-transfers` 读取，设备行用量由[Rust 设备传输用量](../feature/2026-12-19-rust-device-transfer-usage.md)定义。

本决定与[Rust + Tauri 网关迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)及[设备管理未迁移门禁](../bug-fix/2026-12-19-rust-preview-gate-unavailable-device-management.md)互链；门禁仍有效，只是认证基础已从内存态收窄为可恢复的 Rust 状态。

## Alternatives considered

移动端需要已认证的会话归档身份。Gateway 复用存储层的 session_sync_namespace，Linux 取本机标识与资料目录、用户名派生不透明的 sessionSync，缺少机器标识时使用当前实例 Cookie 名。草稿按网关与用户名隔离，列表缓存标签按当前进程实例与本次登录隔离。匿名响应省略这三项。将其全部绑定到登录令牌会使登录轮换丢失原有归档身份，全部复用稳定网关 ID 又会让不同登录沿用列表缓存。原版网页读取历史遇到尚未提供的 /sync 时沿用既有 timeline/detail 路径。

继续把会话放在进程内并在每个监听器创建一个 `Auth` 最容易保持现有测试，但重启会使登录设备消失，多网卡入口的失败计数和准入规则也会分裂，不能作为设备管理基础，因此不采用。

直接读取或并发写入旧 Python `auth-sessions.json` 能减少迁移工作，但会共享未版本化格式、跨运行时锁和旧凭据目录，违反新资料目录单写者边界；旧资料导入必须另做显式、可回滚的迁移，因此不采用。

只增加 `devices` IPC/API 并返回空设备列表能够先让页面“可用”，却会伪造会话、IP 规则和用量能力，且绕过本机管理权限；在 Auth 管理事务完成前不添加 facade。

接受任意 `X-Forwarded-For` 或 `CF-Connecting-IP` 可以兼容部分反向代理，但直接 HTTP 入口无法证明代理身份，会让浏览器伪造来源绕过封禁或白名单；可信代理解析与安全 HTTPS Host 边界必须单独落地，当前明确拒绝这些头。

## Consequences

Rust Gateway 重启后能够恢复登录会话、配对 grant 和来源封禁状态，所有监听入口共享同一认证账本；密码身份改变会安全撤销旧授权。失败计数和访问规则不再被不同入口或伪造转发头绕过。代价是增加 SQLite 状态文件、启动时严格校验和认证写入失败时的 fail-closed 行为；旧 Python 账户、绑定和设备资料仍不会自动导入。

设备管理由 Linux 控制台调用。完整设备指纹和可信代理解析仍待迁移。直接 HTTP 始终以实际连接的来源判断准入。

## Verification

- `cargo test --locked -p bridge-domain`：11 项通过。
- `cargo test --locked -p bridge-storage`：24 项通过，覆盖重开、损坏/schema、大小上限和 Unix 私有权限。
- `cargo test --locked -p bridge-gateway`：86 项通过，覆盖认证状态、配对、来源 IP、重启恢复和现有 HTTP/生命周期契约。
- 历史 `bridge-control` IPC 测试曾覆盖当前/stale instance 与私有通道重连；桌面侧车移除后该 crate 已从工作区删除。
- 历史 `cargo test --offline -p bridge-desktop`：12 项通过；当时实现直接调用内嵌 Gateway，并验证停止/退出生命周期及实例 fencing，不代表当前 desktop crate 依赖或承载 Gateway。
- `cargo clippy --locked -p bridge-gateway --all-targets -- -D warnings`：通过。
- 未读取旧 Python 认证资料、未连接真实用户会话；Windows 实机设备管理仍按门禁记录为未验收。
