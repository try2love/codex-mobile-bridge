# Agent Note: 独立 Rust 网关的本机管理通道

Status: implemented
Archived: 2026-12-19

本文记录曾用于 Tauri 桌面管理 sidecar Gateway 的私有 IPC 方案。桌面生命周期先由[同进程 Tauri 桌面和 Linux CLI 决策](2026-12-16-rust-single-process-hosts.md)取代，后由独立 worker 决策短暂恢复；目前桌面已再次改为[同进程 Tauri Gateway](2026-12-19-rust-desktop-embedded-gateway.md)，不再编译或使用本篇的命名管道/Unix socket 管理层。本篇保留端点隔离与实例核验的历史理由和早期预览记录；Linux CLI 的独立服务控制实现属于 `bridge-cli`，并非本篇 IPC crate。

## Problem

手机还在查看聊天时，用户可以完全退出桌面控制台。重新打开的控制台没有原进程的句柄或标准流，需要确认哪个网关持有该资料目录，再向它查询状态、请求停止或管理配对。桌面网页的登录权限不能自动包含这些管理权限。

## Decision

Tauri 的 `invoke` 只负责本地页面到桌面 Rust 进程。控制台通过当前安装目录旁的 `bridge-gatewayd` worker 接管独立 Gateway，不把网关生命周期绑定到窗口。`bridge-control` 在 Windows 使用拒绝远程客户端的命名管道，在 macOS 和 Linux 使用 Unix 域套接字。编译时只选一种传输，统一使用带长度限制的请求和响应，不增加 TCP 管理端口。

网关持有资料目录的独占锁。每次启动都创建新的实例 ID 和随机控制密钥，在端点就绪后原子发布私有记录。记录用于定位实例，不能单独证明进程仍在线。重新打开控制台要从管理端点取得同一实例的响应；停止和签发配对还要与调用方所见实例一致。停止请求只发给对应实例，不按缓存 PID 结束进程。配对只能针对已经监听的局域网入口；网页只能兑换短期一次性授权。

Web 的 `/api/updates` 用 WebSocket 或 SSE 发失效通知，业务数据仍由原路由读取。这个订阅不经过 Tauri。原生 Codex 协议和 SSH 标准流也不经过网关管理端点。读取本地历史不代表拥有原生执行权限。

Tauri 的 `desktopSessions` 客户端列表通过相同私有 IPC 读取网关的 `/api/clients` 库存 DTO；HTTP 路由和 IPC 共享同一个库存构造器，不复制客户端/WSL 状态模型。IPC 请求绑定当前网关实例；实例变化则拒绝并要求刷新。没有运行中的网关时返回空库存，不为只读列表启动 worker。该操作不绕过 HTTP 登录访问 `/api/clients`，也不复用 Web session 或 CSRF 凭据。

`desktopSessions` 的 `toggle-client` 还允许 Tauri 对本机 Codex 入口执行 profile 启用/停用，并通过同一个实例核验的私有 IPC 返回更新库存。Gateway HTTP local-management 与 IPC 复用同一 profile 写入、并发锁和原子状态更新逻辑；Tauri 不直接写 profile、不借用网页登录/CSRF，也不启动或退出 Codex。IPC 仅接受 provider `codex`、布尔启用状态及 `quitDesktop:false`，网关停止或实例变化时拒绝。为区分新增的写操作能力，Windows 命名管道与 Unix socket 端点更名为 v2，旧 worker 不兼容回退。

本次回归中，Linux ext4 `cargo-linux.sh test --offline -p bridge-control --test worker --lib` 通过 6 项单元/控制测试和 1 项 detached worker 测试；worker 测试确认旧实例拒绝、停用持久化、库存回读和网关 PID 不变。`cargo-linux.sh test --offline -p bridge-desktop --bin bridge-desktop` 8 项通过，覆盖严格请求字段、拒绝退出 Codex、停止时不启动网关。Windows MSVC `cargo test --offline -p bridge-control --test worker --lib` 6 项通过、桌面二进制 8 项通过；Linux ext4 `cargo-linux.sh fmt --package bridge-control --package bridge-desktop --package bridge-gateway -- --check`、control/desktop Clippy 与前端 `node --test tests/desktop-sessions-ui.test.cjs`（280 项）通过。`cargo test -p bridge-gateway --lib local_codex_enablement_is_persisted_without_stopping_codex` 目前不能编译测试模块：既存 `rust/gateway/src/workspace.rs` 第 646、648、649 行将 `String` 错误值用 `?` 转换为 `anyhow::Error`。Linux Windows-GNU 跨目标检查因环境缺少 `x86_64-w64-mingw32-gcc` 停止；但 Windows 原生 MSVC release 包构建完成并通过安装事务。

2026-12-18 用当前工作树构建并安装 Windows 预览 `.local/windows-preview/20261218-225123-464/record.json`，ZIP SHA-256 为 `fab7b15ce121c5dd4059cdf26f32215396b7163e3d25c24259281231fb3a3e9a`，安装后 7 个 payload 文件摘要匹配。新 Tauri PID `42760` 与 Gateway PID `38636` 运行，HTTP `/` 和匿名 `/api/auth` 均返回 200。通过新 UI 将 Codex 入口停用、确认状态显示“未启用”，再启用并确认恢复；`profile.json` 的 `codexEnabled` 回读为 true，HTTP 和 Tauri 控制台始终可用，Gateway 进程未重启，Codex PID `11192` 和 `19548` 未被操作。真实 UI 切换证实新命名管道 v2、HTTP/IPC 共享 profile 更新和库存刷新工作；没有连接或写入 Codex 会话。此前 UI click 瞬间受计算机使用插件检测到用户输入事件，随后经受支持的状态刷新和真实点击完成验收。

## 当场审计

- [整体重构](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)部分落地；[桌面事件总线](2026-11-30-desktop-event-bus.md)和[网页订阅](2026-11-30-gateway-update-subscriptions.md)仍分别持有桌面刷新和网页失效规则。早期同进程宿主选择已被新的分离进程决定取代。
- [单项网络设置](../feature/2026-11-29-network-settings-restart.md)与管理操作部分重叠。预览版只在网关停止时改配置，不支持旧版在线变更及任务确认流程。
- 其他命中涉及官方远控、更新交接、云端转发、历史补读、原生退出及文件授权，保留各自的独立约束。没有同目标提案需要否决或归档。

## Alternatives considered

同一进程内直接调用 Rust 函数最简单，但完全退出控制台会使网关同时退出。只使用父子进程标准流不需要额外端点，重启控制台后却无法复用原管道。复用旧版文件通道便于过渡，但每个操作都要发布请求文件并处理超时清理。回环 HTTP 便于调试，却要额外管理本机网络入口，不能复用手机端的权限；让 Tauri 直接调用 `/api/clients` 还会要求它借用网页登录/CSRF 身份或削弱认证守卫，因此客户端库存与启停操作沿用实例核验后的本机 IPC。直接由 Tauri 写开关 profile 会绕过 Gateway profile 写锁和原子运行态，故写入留在 Gateway 内，并让 HTTP 与 IPC 共享实现。

## Testing

Windows 的 `independent_management_and_web_contract` 启动隔离网关，通过另一个命令行进程核对实例，拒绝重复启动和过期实例的停止请求，并确认 HTTP 不能停止网关。正常停止后记录清除。临时目录只含合成数据。Edge 和 WebKit 的现有页面分别在宽屏通过 WebSocket、窄屏通过 SSE 显示新增回复。

## Consequences

控制台不常驻也能保持网页服务，代价是维护两个平台实现及控制记录的生命周期。控制密钥依赖资料目录仅当前用户可读；它不能隔离同一用户下的其他进程。私有客户端库存读取与 Codex `enable-only` 开关都绑定现存 Gateway 实例；停止时库存返回空列表、写入拒绝且不启动服务。开关只控制本机 Codex 手机入口权限，状态 DTO 的 `toggleBehavior` 指示 Web 等待文案不得声称启动或退出了电脑 App。Windows 新版安装已通过真实 UI 停用/启用、profile 回读与 HTTP 存活验收，但 owner 与会话未连接；独立资料目录不是旧资料迁移，macOS/Linux 桌面端仍未原生验收。
