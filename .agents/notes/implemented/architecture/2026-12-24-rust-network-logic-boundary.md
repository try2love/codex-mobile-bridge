# Agent Note: Rust 网络地址接口连接校验与退避纯逻辑包

Status: implemented

## Problem

`bridge/features/network/` 中的局域网地址与网卡选择、虚拟接口过滤、旧地址向网卡身份迁移、固定入口与 SSH/NAS/Tailscale/Cloudflare 连接配置校验、动态 LAN Origin 与显式 IPv6 监听规划，以及按远端主机隔离的指数退避状态机，原本散落在 `addresses.py`、`interfaces.py`、`retry.py` 及 `access.py`、`adaptation.py`、`runtime.py`、`server_connection.py` 的纯逻辑分支中。若直接并入平台层或网关运行时，会把操作系统枚举、隧道进程、凭据读取与纯策略校验混在同一 crate；若在未完成调用方改接前直接删除这些 Python 模块，则会破坏仍导入它们的桌面、CLI 与远端客户端路径。

## Decision

新增独立业务包 `rust/network`（包名 `bridge-network`），收录于根 `Cargo.toml` 的 `workspace.members` 与 `scripts/check-rust-boundaries.cjs` 叶节点白名单，仅依赖仓库已有的 `serde`、`serde_json` 与 `url`，不改动隧道、云密钥或访问控制实现。

`bridge-gateway::lan_interfaces` 与 `RunningGateway` 启动时的局域网监听过滤将 `bridge-platform::lan_interfaces()` 映射为 `bridge_network::InterfaceRow`，经 `normalize_rows`、`eligible_lan_addresses` 与 `is_virtual_interface` 统一排除 `docker`/`veth`/`virbr`/`utun`/`vEthernet`/VPN 等虚拟网卡与非 RFC1918 私网地址（同时保持 Tauri `bridge-desktop` 绝不链接 Gateway 或 HTTP listener）；`bridge-transport::SshRemoteLibraryFactory` 接入 `HostRetryRegistry`，为同一 SSH alias 的远端读取器提供单飞探测与指数退避状态机，同时将远端 helper 返回的 `Unavailable` 应用层错误与传输失败区分开来。

`bridge-network` 只接收调用方传入的网卡行、默认路由文本/JSON 与可选 SSH 配置文本快照，不枚举宿主网络、不绑定监听端口、不读取凭据或发起任何网络连接，完整覆盖以下纯逻辑契约：

- **地址与网卡范围**：`valid_ipv4`、`selected_addresses`、`normalize_rows`、`is_virtual_interface`、`eligible_lan_addresses`、`selected_interfaces`、`addresses_for_interfaces`、`bindings`、`network_signature` 保持原 RFC1918 私网筛选、虚拟前缀/token/`IF_TYPE_TUNNEL`(131)/`IF_TYPE_SOFTWARE_LOOPBACK`(24) 排除，以及未选/空列表/显式网卡/关闭 LAN 四种截然不同的监听绑定语义。
- **旧配置 fail-closed 迁移与自适应控制**：`migrate_addresses_to_interfaces` 与 `migrate_legacy_interface_records` 在物理网卡与虚拟桥接共享 IP 时优先唯一物理 owner，缺失或多物理网卡冲突时返回空选择而非回退自动开放局域网；仅当 `config.json` 与 `desktop.json` 的旧 `lanAddresses` 完全一致时才恢复中断迁移。`validate_adaptation_setting`、`parse_saved_adaptation_setting` 与 `parse_adaptation_control` 保持严格布尔校验。
- **连接配置与监听规划校验**：`origin` 规范化 HTTP/HTTPS 源并压缩括号内 IPv6 字面量、拒绝空白/路径/查询/凭据/区域标识；`lookup_ssh_config` 与 `resolve_ssh_endpoint` 解析 `Host` 通配与否定规则并拒绝 `ProxyJump`/`ProxyCommand` 跳板；`server_ip_url` 仅接受字面量公网全局 IP，拒绝私网、CGNAT、回环与域名猜测；`validate_preference_entry` 与 `validate_connections` 保留精确字段错误（`field` 与 `connectionId`）、单实例 `quick`/`tailscale` 限制、重复 HTTPS 地址拒绝、同 SSH 目标回环端口去重及 NAS 非回环同端口上游约束。`build_listener_plan` 与 `DynamicOriginTracker` 保留无密码模式下禁止非回环 IPv6（如 `::`）与 Tailscale Funnel 的认证边界，并仅增删动态 LAN HTTP Origin，绝不清空固定 HTTPS 或回环白名单。
- **远端连接退避状态机**：`ConnectionRetry` 与 `HostRetryRegistry` 保持按主机别名隔离的单飞探测（`checking`）、30 秒起步至 600 秒封顶的指数退避与 `0.8..=1.2` 抖动、手动重试绕过冷却期、应用层错误重置传输失败计数，以及基于 `generation` 忽略过期并发结果的语义。

由于 `bridge/app/desktop.py`、`run.py`、`bridge/clients/{codex,claude}/remote.py`、`bridge/features/network/runtime.py` 等仍有活动 Python 导入，当前不删除 `bridge/features/network/*.py` 或对应 Python 测试文件，也不放置伪造空壳模块。

## Existing decisions reviewed

- [Rust 工具包与 Python 残留审计](2026-12-24-rust-python-residual-audit.md) — 约束 Python 残留盘点口径；未改接完成的活动 Python 模块继续由残留审计追踪，直到调用方切换后物理移除。
- [源码网关显式 IPv6 监听](../feature/2026-11-21-explicit-ipv6-listeners.md) — `build_listener_plan` 与 `normalize_ipv6_listeners` 继承其 IPv6 去重、拒绝区域标识、无密码仅允许 `::1` 回环及精确 `http://[::1]:<port>` Origin 规则。
- [网络设置按操作保存](../feature/2026-11-29-network-settings-restart.md) 与 [网络入口局部生效](../bug-fix/2026-12-07-live-network-entries.md) — Tauri 桌面自身不运行 Gateway 或 HTTP listener；`bridge-network` 的监听规划与动态 Origin 追踪仅供服务端/CLI 入口及配置校验复用，不向桌面宿主引入 listener。
- [网络恢复默认开启](../feature/2026-12-07-network-recovery-default.md) — `parse_saved_adaptation_setting` 保持缺省开启、显式 `false` 或非法类型关闭的持久化解释。

## Alternatives considered

### 并入 `bridge-platform` 或 `bridge-domain`

`bridge-platform` 已有基于 `if-addrs` 的轻量 `lan_interfaces()`，但它属于系统接口读取层，不包含旧配置迁移、连接字段校验、Origin 规范化或 SSH 退避状态机；`bridge-domain` 则被 `check-rust-boundaries.cjs` 严格限制为仅依赖 `serde` 与 `uuid`，引入 `serde_json` 和 `url` 会扩大基础领域包外部依赖面。独立 `bridge-network` 叶包既保持零本地依赖，又能在合成快照上完整测试全部纯策略。

### 先删除 `addresses.py`、`interfaces.py`、`retry.py` 并留兼容桩

删除或改成 stub 会直接破坏尚未改接的 `run.py`、`bridge/app/desktop.py` 与远端客户端模块，违反“只删有 Rust 等价且已集成验证过的 Python，禁止以 stub 冒充等价”的迁移红线；因此保留原 Python 文件至调用方统一切换。

## Consequences

新增 `rust/network` 提供了无系统副作用、可离线独立测试的网络纯逻辑实现，覆盖地址、网卡、连接校验、监听白名单和退避状态机，并已合入根 workspace、边界门禁以及 `bridge-gateway` 局域网筛选和 `bridge-transport` SSH 远端读取退避。代价是旧 Python 桌面/隧道运行时（`bridge/app/desktop.py`、`bridge/features/network/runtime.py` 等）仍需在整体退役前继续保留 `bridge/features/network/*.py`。本包不替代平台原生网卡枚举、路由事件 watcher、TLS/HTTP 探活或真实 SSH 隧道进程管理。

## Verification

在根工作区离线执行 `cargo test --locked --offline -p bridge-network -p bridge-transport -p bridge-gateway`、`cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 全部通过。
