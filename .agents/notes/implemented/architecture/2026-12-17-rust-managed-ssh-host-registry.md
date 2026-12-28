# Agent Note: Rust 受管 SSH 主机身份只读登记

Status: implemented

本篇的 Gateway HTTP allowlist/route 说明是早期服务契约；当前 Windows Tauri 通过本机 HostId 命令解析同一受管登记，并以用户确认的 Linux x64 helper 执行只读列表/历史/observe，详见[Tauri SSH helper 读取架构](2026-12-21-tauri-managed-ssh-helper.md)。HostId 校验和 SSH alias 不能由客户端提交的安全约束仍有效。

## Problem

现有网页列表以 Codex App 保存的 `hostId` 选择远端主机，并从 `/api/sessions?host=local` 获取登记主机列表。Rust Gateway 以前对所有非本地主机一律回答未知主机，因此不能区分已登记目标与网页任意输入。直接接收客户端 SSH alias 或把远端 UUID 当成本机 thread 路由会越过目标身份边界。

## Decision

`bridge-codex` 只读解析当前选定 `CODEX_HOME` 中的 `.codex-global-state.sqlite`。数据库存在时，仅查询 `settings` 表 `scope='global'` 且 key 为 `codex-managed-remote-connections` 的值；读取失败时绝不退回旧 JSON。只有数据库不存在时才兼容读取 `.codex-global-state.json`。注册项使用不透明 `hostId` 区分目标、`alias` 仅在 Gateway 内部保留，默认展示名回退到 alias。

HostId 必须非空、去除首尾空白后不变、不含控制字符且不超过 256 字节；alias 必须非空、不以 `-` 开始、不含空白或控制字符且不超过 255 字节。displayName 无效时回退 alias。重复 HostId 全部拒绝，避免目标路由不确定。列表响应只暴露 HostId，不泄露 SSH alias。读取使用 SQLite 只读连接；Codex 索引或全局设置损坏时，Gateway 继续返回可读取的本机列表并将整体 `complete` 标记为 false。

本地受管 HostId 是 Gateway HTTP 目标 allowlist；未登记 host 仍返回 400。后续[SSH 只读会话路由](2026-12-17-rust-ssh-readonly-gateway.md)现将已登记的 List/History/HistoryPage/HistoryDetail/ModelCatalog/Observe/DiscoveryDiagnostics 接入随 Windows 包提供、摘要匹配且已预安装的 Rust helper；缺少 factory 或 helper 时仍失败关闭，不调用 Python、WSL 或本机 fallback。Observe 与诊断只传只读白名单元数据；当前 stdio helper 协议版本 4，明确拒绝版本 1/2/3 帧，不再兼容旧协议。远端写入与创建继续关闭，首次部署、升级确认及可信发布来源流程仍未配置。底层 `Remote` 通过受控调用接收语法校验后的 SSH alias、helper 版本和摘要；远端路径按版本与摘要分目录，启动前重算摘要。严格 host-key 及无转发参数见[Rust SSH helper 版本化调用与启动核验](2026-12-17-rust-ssh-helper-versioned-invocation.md)。

## Existing decisions reviewed

- [Rust + Tauri 总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：完整 SSH/WSL 能力和 helper 来源验证仍是验收要求；本切片只建立身份发现，不降低要求。
- [Codex 列表渐进显示](../bug-fix/2026-10-16-codex-list-first-paint.md)：本地 HostId 清单、逐主机请求、本机优先展示与 unavailableHosts 语义保持不变。
- [SSH 离线隔离与退避](../bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)：不同主机读操作隔离、主机退避以及失败时保留本机功能仍有效；本切片尚未创建 SSH 操作。
- [CLI 来源和被动历史发现](../feature/2026-10-14-codex-cli-access.md)：持久 HostId、SSH alias、目标侧来源与路径必须分别保留；列表发现不执行原生恢复。
- [Codex rollout 历史分页](2026-12-17-rust-codex-rollout-history-pages.md)：跨主机 page/detail 继续使用宿主会话游标，但必须先有不可混淆的 host 路由。
- [Rust SSH helper 版本化调用与启动核验](2026-12-17-rust-ssh-helper-versioned-invocation.md)：底层 helper transport 已限定版本化缓存和 SSH 连接选项，但本篇仍负责 HostId allowlist 与 Gateway fail-closed 语义。
- [Rust Gateway 受管 SSH 主机只读路由](2026-12-17-rust-ssh-readonly-gateway.md)：在此 HostId/alias 身份映射上提供只读 `Library` 路由；远端写操作与助手部署仍不开放。

## Alternatives considered

从 HTTP query 接受 alias 可减少服务端登记解析，却会允许网页选择或注入任意 SSH 目标，故拒绝。SQLite 数据库错误时退回旧 JSON 有机会复活已删除的主机配置，与既有 Codex App 迁移语义冲突，故只在 SQLite 文件不存在时兼容旧文件。把 `Remote` 按 UUID 直接并进本机列表会混淆 UUID 重复的主机；因此后续只在逐次明确 HostId 的读取请求中路由，并在响应记录与项目 key 中保留 HostId。

## Testing

`cargo test --offline --locked -p bridge-codex remote_hosts::tests::` 验证 SQLite 权威设置、缺少数据库时的旧 JSON 兼容、损坏 SQLite 不复活旧配置、非法/重复 HostId 与 alias 拒绝。Gateway API fixture 确认本机列表仍成功、仅暴露去重 HostId、任意伪造 host 返回 400，且全局状态损坏不会隐藏本机行；远端读路由及其 fail-closed 情形见[SSH 只读路由记录](2026-12-17-rust-ssh-readonly-gateway.md)。`bridge-transport` alias 测试确认登录 alias 被保留、选项/空白/换行输入被拒绝。

## Consequences

前端可发现已登记 SSH HostId；携带已安装匹配 helper 的 Windows Gateway 现在能够只读读取远端会话/历史，helper 不可用或 Codex 全局登记损坏时仍失败关闭。本篇继续约束 HostId allowlist、alias 保密和损坏登记隔离。首次/升级部署确认、摘要来源认证、远端 backoff 与 WSL 被动不唤醒发现仍未实现。
