# Agent Note: Rust WSL Codex 精确停止

Status: implemented

## Problem

Windows Rust 客户端已经能通过版本化 helper 被动读取已登记 WSL Codex 会话，但不能中断用户明确指定的运行任务。把 stop 交给普通只读读取器会重现跨层写入，失败后重发还可能再次影响会话；Helper 升级也不能丢失“结果未知、禁止重放”的回执。

## Decision

Windows WSL Codex 仅新增精确 stop 写操作，不开放 send、审批、恢复或任意 RPC。`bridge-app` 以 `RemoteWriter` 和 `WslRemoteWriterFactory` 表达写入端口；`bridge-transport` 的版本 5 stdio 协议增加类型化 `Stop { thread, turn, request }` 请求与 `Delivery` 响应。早期桌面 Gateway 路由只允许已登记且当前运行的 WSL 目标使用 writer；当前 Tauri 不运行 Gateway，因此不提供该写入入口。SSH、未知 HostId、停用目标、能力未配置或 helper 错误均失败关闭，不回退本机或 Python。远端不会为停止操作加载或恢复未载入线程。

Helper 先复核 Codex 线程 owner，提交前再次核验 owner，并要求活跃 turn ID 与请求给出的 turn ID 精确相同。回执使用目标用户 `$HOME/.local/state/codex-mobile-bridge/writes/receipts.sqlite3`，不放入随 helper 版本和摘要变化的缓存目录；数据库先持久化 `unknown` 再写入原生协议，已存在的同请求返回历史状态，冲突身份拒绝，未知状态不重新发送。目录和数据库限制为当前目标 UID 的私有路径，SQLite 打开启用 `SQLITE_OPEN_NOFOLLOW`，拒绝符号链接数据库。

WSL 登记与既有只读 host 路由约束见[WSL 只读 helper 路由](../architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)；Linux Codex 私有控制链接与 owner proof 见[Linux Codex 控制链接核验](../bug-fix/2026-12-19-linux-codex-control-symlink-owner.md)。本篇的桌面 Gateway 写入路径已由[当前桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)取代，不可作为当前 Tauri 功能；Linux CLI 服务生命周期仅由[无套接字 CLI 服务控制](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)约束。

## Alternatives considered

- 暂不提供任何 WSL 写入可避免引入远端副作用；但无法满足用户要求的 Codex 停止能力，因此只开精确 stop，不扩大到消息和审批。
- 把回执留在 helper 版本/摘要缓存可让一次安装状态局部化；升级后却会遗忘未知结果并可能再次派发，因此改用目标用户稳定状态目录。
- 复用父进程的本机 owner 缓存可以减少远端请求；缓存无法证明目标 Linux daemon/socket 仍是同一 owner，因此在目标 helper 内核验并在串行写锁内复核。
- 路由到 SSH writer 可复用同一 helper 协议；目前 SSH writer 能力未开放，不能把 WSL 身份转换为 SSH alias，故 SSH 继续只读。

## Verification

- Linux ext4 定向 Cargo 测试覆盖 WSL 路由与 stop、SSH 只读、版本 5 typed stop / 无 writer 拒绝、旧协议帧拒绝、稳定未知回执、数据库链接拒绝及 Linux owner proof。
- 当前定向结果：`bridge-codex` 103 项通过、1 项忽略；`bridge-gateway` 94 项与 2 项生命周期测试通过；`bridge-platform` 16 项、`bridge-remote` 6 项、`bridge-transport` 18 项和 helper stdio 集测 1 项通过。
- 获准 SSH 主机上的 v5 helper 握手与 100 项只读列表通过；该主机有 Magpie 会话，但目标 app-server peer 与当前选中 Codex 可执行文件身份不一致，因此 Observe 和模型目录返回 unavailable。为避免影响真实会话，没有重启 Codex；仅合成 CC Switch/Magpie fixture 通过，不代表真实 provider 兼容验收。
- 未运行 stop 或其他真实写 RPC，未启动真实 Windows WSL Codex helper，也未访问已安装 Bridge 登录态；本地合成测试不等于 Windows WSL 端到端验收。

## Consequences

Windows WSL 会话在 UI 能力声明中可精确中断当前活跃 turn；未知结果跨 helper 更新仍保留且不会自动重放。增加目标用户的私有 SQLite 状态文件与 schema 管理责任；SQLite 链接检查防止最终数据库路径被替换为符号链接。当前只覆盖 stop，不代表 WSL/SSH 已获得通用写入能力，也不证明原生 WSL 发行版边界已完成现场验收。
