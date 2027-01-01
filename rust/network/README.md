# bridge-network

独立纯逻辑网络配置包（自身声明 `[workspace]`），承载 `bridge/features/network/` 中的地址、接口、连接配置校验、重试与监听配置纯逻辑：

- `interfaces`：IPv4 可用地址过滤、网卡行归一化与排序、虚拟网卡前缀/token/`if_type` 识别、可发布私网 LAN 地址筛选、旧 IP 选择到唯一网卡身份的 fail-closed 迁移、默认路由快照签名。
- `selected_addresses` / `bindings`：LAN IPv4 地址与网卡选择校验、启动监听绑定解析。
- `connection`：HTTP/HTTPS Origin 规范化（含压缩 IPv6 字面量与端口省略）、SSH `~/.ssh/config` Host 模式查询与跳板（`ProxyJump`/`ProxyCommand`）拒绝、公网 IP HTTPS 推导、单条/多条外网连接（`lan`/`quick`/`cloudflare`/`server`/`nas`/`tailscale`/`external`）字段级校验与冲突拒绝、`ListenerPlan` 监听与 Origin 白名单构建（含无密码禁止非回环 IPv6 与 Tailscale Funnel）、`DynamicOriginTracker` 动态 LAN HTTP Origin 跟踪、网络自适应开关校验与旧双文件恢复迁移记录计算。
- `retry`：`ConnectionRetry` 与 `HostRetryRegistry` 按别名隔离的单飞探测、指数退避（30s 起步、600s 封顶、0.8–1.2 抖动）、手动重试、应用错误与传输故障区分及陈旧代次隔离。

## 边界与集成要求

1. 本包不枚举真实系统网卡、不绑定 socket、不发起 SSH/HTTP/隧道/云请求、不读取凭据或修改隧道与访问控制。
2. 协调者集成时，移除 `rust/network/Cargo.toml` 内的独立 `[workspace]` 表与独立 `rust/network/Cargo.lock`，在根 `Cargo.toml` 加入 `"rust/network"` 与 `bridge-network = { path = "rust/network" }`，将 `serde`/`serde_json`/`url` 切换为 `.workspace = true`，并在 `scripts/check-rust-boundaries.cjs` 将 `bridge-network` 登记为无本地依赖叶节点（外部依赖仅 `serde`、`serde_json`、`url`）。
3. 调用方接线完成后，再移除仍被活动 Python 模块导入的 `bridge/features/network/{addresses,interfaces,retry}.py` 及对应纯逻辑 Python 测试片段。
