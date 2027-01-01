# Agent Note: Rust 设备传输用量

Status: implemented

## Problem

Rust Gateway 已迁移登录设备、撤销/封禁和 IP 规则，但设备页仍拒绝 `usage`，Web 工作台也没有 `/api/session-transfers`。旧实现按已认证登录 owner 汇总 Codex/其他 provider 的会话响应体字节，并在设备撤销、封禁或主动登出时清理对应统计；仅显示零值会掩盖真实缺失。

## Decision

`bridge-storage` 使用 `session-transfer.sqlite3` 保存传输统计，字段与现有 Python 表兼容。打开既有表时补齐 `method`、`host_label` 和 `reused_bytes` 列，保留已有记录；数据库使用 WAL、NORMAL 同步和 Unix `0600` 文件权限，路径拒绝符号链接与未知表结构。每行以认证 token 的 SHA-256 owner 摘要、provider、host、session 复合键聚合，不保存 bearer token。

Axum `guard` 只在认证通过后为 `GET /api/sessions/{uuid}/...` 及预留的 desktop-session 读取路由附加内部 owner；成功的 2xx 响应通过 frame-preserving 流包装器统计实际 body data 字节，完整读到 EOF 后再写入 SQLite。包装保留流式背压与 trailer，不缓冲完整响应，不计 304、失败响应或被提前关闭的 body。至多 1 MiB 的 JSON body 用于提取 title、method、hostLabel 和 sync 的 reusedBytes；超限时仍计字节，但这些可选展示字段为空。当前 Rust Gateway 不压缩响应，因此统计的是服务端发出的原始 body 字节。

已登录 Web 工作台通过受认证的 `GET /api/session-transfers` 读取当前登录汇总；设备页通过主窗口 Tauri `AuthDevicesCommand::Usage` 查询仍有效的指定设备，不增加公开设备管理路由。主动登出、显式撤销和封禁会清除相应 owner 的统计；过期、规则筛除和自动封禁不清除孤儿记录，保持旧实现行为。

## Existing decisions reviewed

- [Rust 认证状态与来源 IP 决定](../architecture/2026-12-19-rust-auth-access-state.md)继续约束 owner、私有数据和桌面管理权限；统计保存在认证状态 blob 之外的专用 SQLite 文件。
- [Rust 桌面登录设备与 IP 规则管理](2026-12-19-rust-desktop-device-management.md)现由本篇补齐用量读取缺口，继续要求设备管理写操作经 Tauri 主窗口命令执行。
- [完整 Rust/Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续要求新客户端不回退 Python，旧资料导入与 Python 客户端运行链退役仍是独立后续工作。

## Alternatives considered

缓冲完整 response body 后解析 JSON 可以精确取得任意长度响应的展示字段，但会破坏大响应的流式背压并造成额外内存占用；因此只为小型 JSON 保存有界元数据缓冲，body 计数本身始终流式完成。

通过 HTTP 暴露设备撤销、封禁或单设备用量查询可以让网页复用统一端点，但会把桌面管理权限扩到 LAN/Web；因此只有用户自己的 `/api/session-transfers` 汇总使用认证 HTTP，单设备操作仍由 Tauri 主窗口处理。

创建全新 schema 可简化 Rust 初版存储，却会丢失同资料目录中的既有统计；因此复用 Python 的表名与兼容字段，只做向前补列，不启动新旧 Gateway 并发写同一资料目录。

## Consequences

Windows Rust 设备页恢复会话传输统计，Web 工作台可读取当前登录的汇总；计量在 HTTP body 流边界进行，不依赖 Python handler、桌面 IPC 或额外后台进程。较大 JSON 的标题/方式/主机标签不一定保留，下载中途断开不写入完整响应统计；Rust 当前未启用 gzip，若后续加入压缩，计量层必须位于压缩之后。其他 Agent 的 session route 仍须在其 Rust API 迁移时接入相同 `TransferContext`。

## Verification

- `cargo test --offline -p bridge-storage`：27 项通过，覆盖旧 Python schema 升级、owner/session 聚合、重开、清理、非法 owner 和 Unix 符号链接拒绝。
- `cargo test --offline -p bridge-gateway`：93 项通过；真实 Axum fixture 验证认证 GET 响应 body 字节、owner 查询隔离、未认证拒绝、设备用量读取及登出清理。
- `cargo test --offline -p bridge-desktop`：13 项通过，包含设备 usage 命令必须绑定当前 Gateway instance。
- Windows 新预览包原位安装和真实设备统计尚未在本切片后重做；合成 Gateway 测试不代替本机登录及真实传输验收。
